//! What a list's draws made readable already (`VICTORY_READS_ONCE=1`; off by
//! default; with `VICTORY_AB` on and off while the title runs).
//!
//! Every draw goes through the views its tables hold: the record's view is
//! fetched (a lock all threads share), a buffer view's host copy is found
//! (`crate::shadow::find`: a count on a copy all threads share), its refresh
//! is asked for (the list's lock and set), a texture's state is asked for.
//! For a view the list went through before, most of that changes nothing:
//!
//! - **A buffer view** (or a constant buffer's, a sampler's: nothing is done
//!   for them) needs nothing again until the list writes title memory
//!   ([`crate::host::HostList::writes`]: the list forgets then which ranges
//!   it refreshed and which its shaders write) or a host copy becomes
//!   card-only ([`crate::cardonly::promotions`]: its bytes must be given back
//!   before another copy of the same memory is read). What a texture's state
//!   does (the list's epoch, [`crate::host::HostList::epoch`]) does not
//!   touch it. Before this, any texture made ready by any draw sent every
//!   buffer view of every later table through it all again.
//! - **A texture read as a shader resource** needs nothing again at the same
//!   epoch of the list with the same depth target tested: what the tables
//!   made afresh already know of their views (`Listed::ready`), here for every
//!   table, by record.
//! - A texture written through unordered access is gone through every time.
//!
//! What a buffer view is read as is part of what is remembered: as a shader
//! resource, or through unordered access by a shader that stores or not
//! (only one that stores declares the writes). A record names a view whole
//! (index and generation of the layer's table of views): another view is
//! another record.
//!
//! What it leans on: the host copy a buffer view's range finds does not
//! change within a list between the title's writes (were it to, the title's
//! own host slot and a table made afresh of the list still show the copy
//! they were made with, which is the one brought up to date first); and a
//! view's resource is not released by the title while a list it records
//! still reads it.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether draws skip what their list made readable already.
pub(crate) fn on() -> bool {
    crate::opted!("VICTORY_READS_ONCE")
}

/// Whether, with [`on`], texture views are skipped too (`VICTORY_READS_TEXTURES`:
/// on unless `0`; with `VICTORY_AB`). Off, only buffer views (and constant
/// buffers', samplers') are: what a texture view needs again goes by rules
/// the layer already had for tables made afresh (`Listed::ready`), but a frame
/// of run `lc-ab3` with both on showed a credit with letters missing (notes,
/// `re_notes/listcost.md`); this leaves the buffer half alone if that ever
/// turns out to be this.
pub(crate) fn textures_on() -> bool {
    crate::toggled!("VICTORY_READS_TEXTURES")
}

/// Whether a table of the title's own slots that holds no texture view is
/// left as it is until the list writes title memory (`VICTORY_OWN_BUFFERS_ONCE=1`;
/// off by default; with `VICTORY_AB`), not only until the list's epoch
/// changes (`VICTORY_OWN_TABLES_ONCE`): the same rule as [`Known`]'s for a
/// buffer view, for the table whole, so that its entries are not looked at.
pub(crate) fn buffer_tables_on() -> bool {
    crate::opted!("VICTORY_OWN_BUFFERS_ONCE")
}

/// Tables of the title's own slots a list went through and found to hold no
/// texture view: by key (table, the group of entries read, hash of their
/// records), the writes and card-only count they were gone through at, and
/// the readers that did. Cleared when the list's tables are given back.
pub(crate) struct BufferTables<R>(std::collections::HashMap<(u64, usize, u64), (u64, u64, Vec<R>), std::hash::BuildHasherDefault<crate::host::AddressHash>>);

impl<R> Default for BufferTables<R> {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl<R: Copy + PartialEq> BufferTables<R> {
    /// Whether `reader` went through the table `key` with nothing changed it
    /// needs since.
    pub(crate) fn ready(&self, key: &(u64, usize, u64), now: &Now, reader: R) -> bool {
        self.0.get(key).is_some_and(|(writes, cards, readers)| *writes == now.writes && *cards == now.cards && readers.contains(&reader))
    }

    /// `reader` went through the table `key`, which holds no texture view;
    /// `now` is the list after that.
    pub(crate) fn note(&mut self, key: (u64, usize, u64), now: &Now, reader: R) {
        if self.0.len() >= MOST {
            self.0.clear();
        }
        let (writes, cards, readers) = self.0.entry(key).or_insert((now.writes, now.cards, Vec::new()));
        if (*writes, *cards) != (now.writes, now.cards) {
            (*writes, *cards) = (now.writes, now.cards);
            readers.clear();
        }
        if readers.len() < 16 && !readers.contains(&reader) {
            readers.push(reader);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// What going through a view does, by what it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Class {
    /// A buffer view, a constant buffer's or a sampler's: depends on the
    /// list's writes of title memory alone.
    Buffer,
    /// A texture view: depends on the list's epoch and the depth target.
    Texture,
}

/// How a view is read: as a shader resource (0), through unordered access
/// by a shader that does not store (1) or does (2), anything else (3).
pub(crate) fn use_code(kind: victory_shader::native::ResourceType, stores: bool) -> u8 {
    use victory_shader::native::ResourceType;
    match kind {
        ResourceType::Srv => 0,
        ResourceType::Uav => 1 + u8::from(stores),
        _ => 3,
    }
}

/// What the list is at now, as far as what a view needs goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Now {
    /// [`crate::host::HostList::epoch`].
    pub(crate) epoch: u64,
    /// [`crate::host::HostList::writes`].
    pub(crate) writes: u64,
    /// [`crate::cardonly::promotions`].
    pub(crate) cards: u64,
    /// The depth target the draw only tests (0: none).
    pub(crate) tested: usize,
    /// Whether texture views may be skipped ([`textures_on`]).
    pub(crate) textures: bool,
    /// Whether a texture view is kept while its own textures did not move
    /// (`crate::moved::used`), not only at the same epoch.
    pub(crate) moved: bool,
    /// [`crate::host::HostList::life`].
    pub(crate) life: u64,
}

/// What a mark that holds says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Held {
    /// Whether it was a view of the tested depth target.
    pub(crate) depth: bool,
    /// Whether a texture's view (`is_texture_view`).
    pub(crate) texture: bool,
    /// The textures its readiness depends on (texture class), or none.
    pub(crate) deps: crate::moved::Deps,
    /// Kept by the moves (`crate::moved`) where the epoch alone would not.
    pub(crate) by_moves: bool,
}

#[derive(Clone, Debug)]
struct Mark {
    class: Class,
    /// The epoch (a texture) or the writes (a buffer) it was gone through at
    /// (or, a texture's, kept at by the moves).
    at: std::cell::Cell<u64>,
    cards: u64,
    tested: usize,
    /// Whether it was a view of the tested depth target.
    depth: bool,
    /// Whether it is a texture's view as `crate::descriptor::host::is_texture_view`
    /// says (what the title's slot of it is marked as).
    texture: bool,
    /// Of the texture class: the textures making it readable depends on.
    deps: crate::moved::Deps,
    /// The list's life it was gone through in.
    life: u64,
}

/// The views a list went through, by record (its two words that name the
/// view) and use. Cleared when the list's tables are given back.
#[derive(Default)]
pub(crate) struct Known(std::collections::HashMap<(u64, u8), Mark, std::hash::BuildHasherDefault<crate::host::AddressHash>>);

/// More than this many records and the list starts over (a bound, not a
/// figure measured: lists read a few thousand views at most).
const MOST: usize = 1 << 14;

impl Known {
    /// Whether the record `key` read as `code` needs nothing done now
    /// (`unmoved(life, at, textures)`: whether none of `textures` moved in
    /// the list since epoch `at` of its life `life`, `crate::moved`).
    ///
    /// A mark kept by the moves is stamped with the present epoch: what held
    /// at its old one holds now (nothing it depends on moved between).
    pub(crate) fn ready(&self, key: u64, code: u8, now: &Now, unmoved: impl FnOnce(u64, u64, &[usize]) -> bool) -> Option<Held> {
        let mark = self.0.get(&(key, code))?;
        let at = mark.at.get();
        let (holds, by_moves) = match mark.class {
            Class::Buffer => (at == now.writes && mark.cards == now.cards, false),
            Class::Texture if !now.textures || mark.tested != now.tested => (false, false),
            Class::Texture if at == now.epoch => (true, false),
            Class::Texture => {
                let kept = now.moved && !mark.deps.bound() && unmoved(mark.life, at, &mark.deps.slice());
                if kept {
                    mark.at.set(now.epoch);
                }
                (kept, kept)
            }
        };
        let deps = if mark.class == Class::Texture { mark.deps } else { crate::moved::Deps::NONE };
        holds.then_some(Held { depth: mark.depth, texture: mark.texture, deps, by_moves })
    }

    /// The record `key`, a view of `class`, was gone through as `code`; `now`
    /// is the list as it is after that. Textures written through unordered
    /// access are not remembered.
    /// `deps`: of the texture class, the textures it depends on
    /// (`crate::moved`).
    pub(crate) fn note(&mut self, key: u64, code: u8, class: Class, now: &Now, depth: bool, texture: bool, deps: crate::moved::Deps) {
        if class == Class::Texture && code != 0 {
            return;
        }
        if self.0.len() >= MOST {
            self.0.clear();
        }
        let at = match class {
            Class::Buffer => now.writes,
            Class::Texture => now.epoch,
        };
        self.0.insert((key, code), Mark { class, at: std::cell::Cell::new(at), cards: now.cards, tested: now.tested, depth, texture, deps, life: now.life });
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// The key of a record's words (tag, index, generation): what
/// `HostHeap::mirror` keeps of a slot.
pub(crate) fn key_of(words: [u32; 3]) -> u64 {
    u64::from(words[2]) << 32 | u64::from(words[1])
}

/// Views gone through, and of them skipped, since the last line: buffers,
/// textures; counted per thread and added every 4,096.
static COUNTED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

thread_local! {
    static COUNTING: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
}

/// A view asked for: whether a texture's, and whether it was skipped.
pub(crate) fn count(texture: bool, skipped: bool) {
    COUNTING.with(|c| {
        let mut n = c.get();
        n[usize::from(texture) * 2] += 1;
        n[usize::from(texture) * 2 + 1] += u64::from(skipped);
        if n[0] + n[2] >= 4096 {
            for (total, n) in COUNTED.iter().zip(n) {
                total.fetch_add(n, Relaxed);
            }
            n = [0; 4];
        }
        c.set(n);
    });
}

/// With the frame line: views gone through per frame over `frames`.
pub(crate) fn line(frames: f64) {
    let n = COUNTED.each_ref().map(|t| t.swap(0, Relaxed) as f64 / frames);
    if n[0] + n[2] == 0.0 {
        return;
    }
    tracing::info!(
        "views of tables gone through by draws per frame (VICTORY_READS_ONCE now {}, VICTORY_READS_TEXTURES now {}): {:.0} buffer views, {:.0} of them skipped; {:.0} texture views, {:.0} of them skipped",
        if on() { "on" } else { "off" },
        if textures_on() { "on" } else { "off" },
        n[0],
        n[1],
        n[2],
        n[3],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use victory_shader::native::ResourceType;

    use crate::moved::Deps;

    fn now(epoch: u64, writes: u64) -> Now {
        Now { epoch, writes, cards: 0, tested: 0, textures: true, moved: false, life: 1 }
    }

    /// Nothing moved.
    fn still(_: u64, _: u64, _: &[usize]) -> bool {
        true
    }

    fn ready(known: &Known, key: u64, code: u8, now: &Now) -> Option<(bool, bool)> {
        known.ready(key, code, now, still).map(|h| (h.depth, h.texture))
    }

    #[test]
    fn a_buffer_view_lasts_until_the_list_writes_title_memory() {
        let mut known = Known::default();
        let srv = use_code(ResourceType::Srv, false);
        known.note(7, srv, Class::Buffer, &now(1, 10), false, false, Deps::NONE);
        assert_eq!(ready(&known, 7, srv, &now(1, 10)), Some((false, false)));
        // A texture's state changed: a buffer view needs nothing.
        assert_eq!(ready(&known, 7, srv, &now(2, 10)), Some((false, false)));
        // The list wrote title memory, or a copy went card-only: again.
        assert_eq!(ready(&known, 7, srv, &now(2, 11)), None);
        assert_eq!(ready(&known, 7, srv, &Now { cards: 1, ..now(1, 10) }), None);
        // Another use, another record: not known.
        assert_eq!(ready(&known, 7, use_code(ResourceType::Uav, true), &now(1, 10)), None);
        assert_eq!(ready(&known, 8, srv, &now(1, 10)), None);
        // A shader that stores declares writes one that does not left out.
        known.note(7, use_code(ResourceType::Uav, false), Class::Buffer, &now(1, 10), false, false, Deps::NONE);
        assert_eq!(ready(&known, 7, use_code(ResourceType::Uav, true), &now(1, 10)), None);
        assert_eq!(ready(&known, 7, use_code(ResourceType::Uav, false), &now(1, 10)), Some((false, false)));
    }

    #[test]
    fn a_texture_view_lasts_for_the_epoch_and_the_depth_target() {
        let mut known = Known::default();
        let srv = use_code(ResourceType::Srv, false);
        let tested = Now { tested: 5, ..now(3, 10) };
        known.note(9, srv, Class::Texture, &tested, true, true, Deps::NONE);
        assert_eq!(ready(&known, 9, srv, &tested), Some((true, true)));
        assert_eq!(ready(&known, 9, srv, &Now { writes: 11, ..tested }), Some((true, true)));
        assert_eq!(ready(&known, 9, srv, &Now { epoch: 4, ..tested }), None);
        assert_eq!(ready(&known, 9, srv, &Now { tested: 0, ..tested }), None);
        // Texture views not skipped at all (`VICTORY_READS_TEXTURES=0`).
        assert_eq!(ready(&known, 9, srv, &Now { textures: false, ..tested }), None);
        // Written through unordered access: never skipped.
        let uav = use_code(ResourceType::Uav, true);
        known.note(9, uav, Class::Texture, &tested, false, true, Deps::NONE);
        assert_eq!(ready(&known, 9, uav, &tested), None);
    }

    #[test]
    fn a_table_of_buffer_views_lasts_until_the_list_writes_title_memory() {
        let mut tables = BufferTables::<u8>::default();
        let key = (0x1000, 7, 0xabcd);
        assert!(!tables.ready(&key, &now(1, 10), 1));
        tables.note(key, &now(1, 10), 1);
        tables.note(key, &now(1, 10), 2);
        assert!(tables.ready(&key, &now(1, 10), 1));
        // Another epoch (a texture moved): still.
        assert!(tables.ready(&key, &now(5, 10), 2));
        // Another reader, other records, written title memory, a card-only copy: not.
        assert!(!tables.ready(&key, &now(1, 10), 3));
        assert!(!tables.ready(&(0x1000, 7, 0xabce), &now(1, 10), 1));
        assert!(!tables.ready(&key, &now(1, 11), 1));
        assert!(!tables.ready(&key, &Now { cards: 1, ..now(1, 10) }, 1));
        // Gone through again after a write: the readers before it are forgotten.
        tables.note(key, &now(1, 11), 1);
        assert!(tables.ready(&key, &now(1, 11), 1));
        assert!(!tables.ready(&key, &now(1, 11), 2));
    }

    #[test]
    fn a_texture_view_lasts_while_its_own_textures_do_not_move() {
        let mut known = Known::default();
        let srv = use_code(ResourceType::Srv, false);
        let at = Now { moved: true, ..now(3, 10) };
        known.note(9, srv, Class::Texture, &at, false, true, Deps::of(0x50).with(0x60));
        let later = Now { epoch: 7, ..at };
        // Asked about its own textures since epoch 3 of life 1.
        let mut asked = None;
        let held = known.ready(9, srv, &later, |life, since, keys| {
            asked = Some((life, since, keys.to_vec()));
            true
        });
        assert_eq!(asked, Some((1, 3, vec![0x50, 0x60])));
        let held = held.unwrap();
        assert!(held.by_moves && held.texture);
        assert_eq!(held.deps, Deps::of(0x50).with(0x60));
        // Stamped with the epoch it was kept at: held there without asking.
        let same = known.ready(9, srv, &later, |_, _, _| panic!("not asked")).unwrap();
        assert!(!same.by_moves);
        let after = Now { epoch: 8, ..later };
        // One of them moved: gone through again.
        assert_eq!(known.ready(9, srv, &after, |_, _, _| false), None);
        // Without the switch: by the epoch alone, as before.
        assert_eq!(known.ready(9, srv, &Now { moved: false, ..after }, still), None);
        // Another depth target tested: again, whatever moved.
        assert_eq!(known.ready(9, srv, &Now { tested: 4, ..after }, still), None);
        // Textures not known (no host copy, a placed view's alias): by the epoch.
        known.note(10, srv, Class::Texture, &at, false, true, Deps::BOUND);
        assert_eq!(known.ready(10, srv, &later, still), None);
        assert!(known.ready(10, srv, &at, still).is_some());
        // A buffer view says it depends on no texture.
        known.note(11, srv, Class::Buffer, &at, false, false, Deps::of(0x50));
        assert_eq!(known.ready(11, srv, &later, still).unwrap().deps, Deps::NONE);
    }

    #[test]
    fn records_are_keyed_by_the_view_they_name() {
        assert_eq!(key_of([0xdead, 3, 2]), 2 << 32 | 3);
        let mut known = Known::default();
        for k in 0..(MOST as u64 + 1) {
            known.note(k, 0, Class::Buffer, &now(1, 1), false, false, Deps::NONE);
        }
        // Started over at the bound.
        assert!(known.0.len() <= MOST);
        assert_eq!(ready(&known, MOST as u64, 0, &now(1, 1)), Some((false, false)));
    }
}
