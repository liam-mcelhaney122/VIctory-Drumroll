//! The layer's own bookkeeping for the title's allocators whose links and nodes lie in the
//! graphics buffer (pure logic; the hooks are in `super`). Each table keeps only what the title
//! keeps inside the buffer; everything the title keeps outside it (packed heads, flags, queues,
//! records, pool objects) stays the title's. Build 1.0.2.1; `re_notes/gfxalloc.md`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// The slab's end-of-list index (read, title+0xcc0f80: `*puVar13 = 0x1ffff`).
pub(crate) const END: u32 = 0x1ffff;
/// A slab is set up only below this count (read: `if (uVar4 < 0x20000)`).
pub(crate) const SLAB_MAX: u32 = 0x2_0000;

/// One slab's free links: `next[i]` is what the title keeps in element `i`'s first dword.
pub(crate) struct SlabTable {
    pub base: u64,
    pub size: u32,
    pub count: u32,
    next: Box<[AtomicU32]>,
}

impl SlabTable {
    /// As title+0xcc0f80 leaves a slab: `i -> i+1`, the last `END`.
    pub fn fresh(base: u64, size: u32, count: u32) -> Option<Self> {
        if count == 0 || count >= SLAB_MAX || size == 0 || base == 0 {
            return None;
        }
        let next = (0..count).map(|i| AtomicU32::new(if i + 1 < count { i + 1 } else { END })).collect();
        Some(SlabTable { base, size, count, next })
    }
    pub fn link(&self, index: u32) -> Option<u32> {
        self.next.get(index as usize).map(|n| n.load(Relaxed))
    }
    /// The push's store. (The title's `lock cmpxchg` right after orders it, as it orders its own.)
    pub fn set_link(&self, index: u32, link: u32) -> bool {
        self.next.get(index as usize).map(|n| n.store(link, Relaxed)).is_some()
    }
    pub fn index_of(&self, address: u64) -> Option<u32> {
        let off = address.checked_sub(self.base)?;
        (off % self.size as u64 == 0 && off / (self.size as u64) < self.count as u64).then(|| (off / self.size as u64) as u32)
    }
}

/// The slabs by their object's address (25 in the build; room for 32). `None` in a slot: seen,
/// but not fresh when first seen (its links are not known; every access goes to memory).
pub(crate) struct Slabs {
    objects: [AtomicU64; 32],
    tables: [OnceLock<Option<SlabTable>>; 32],
}

impl Slabs {
    pub const fn new() -> Self {
        Slabs { objects: [const { AtomicU64::new(0) }; 32], tables: [const { OnceLock::new() }; 32] }
    }
    /// The table of the slab object `object`, made by `make` the first time it is seen.
    pub fn get(&self, object: u64, make: impl FnOnce() -> Option<SlabTable>) -> Option<&SlabTable> {
        if object == 0 {
            return None;
        }
        for (i, slot) in self.objects.iter().enumerate() {
            let held = slot.load(Relaxed);
            let mine = held == object || (held == 0 && slot.compare_exchange(0, object, Relaxed, Relaxed).map_or_else(|now| now == object, |_| true));
            if mine {
                return self.tables[i].get_or_init(make).as_ref();
            }
        }
        None
    }
    pub fn known(&self) -> (usize, usize) {
        let seen = self.objects.iter().filter(|o| o.load(Relaxed) != 0).count();
        let fresh = self.tables.iter().filter(|t| matches!(t.get(), Some(Some(_)))).count();
        (seen, fresh)
    }
}

/// A pool-block node as the title writes it: `{+0 next, +8 owner, +0x10 stamp}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Node {
    pub next: Option<u64>,
    pub owner: Option<(u64, u32)>,
}

/// The nodes by their address in the pool, sharded.
pub(crate) struct Nodes {
    shards: [Mutex<Option<HashMap<u64, Node>>>; 16],
}

impl Nodes {
    pub const fn new() -> Self {
        Nodes { shards: [const { Mutex::new(None) }; 16] }
    }
    fn shard(&self, at: u64) -> std::sync::MutexGuard<'_, Option<HashMap<u64, Node>>> {
        let i = ((at >> 3) ^ (at >> 11)) as usize & 15;
        self.shards[i].lock().unwrap_or_else(|p| p.into_inner())
    }
    fn with<T>(&self, at: u64, f: impl FnOnce(&mut HashMap<u64, Node>) -> T) -> T {
        let mut g = self.shard(at);
        f(g.get_or_insert_with(HashMap::new))
    }
    /// title+0x18849c / +0x2474afc: a node and its next (a node there before is replaced).
    pub fn link(&self, at: u64, next: u64) {
        self.with(at, |m| {
            m.insert(at, Node { next: Some(next), owner: None });
        });
    }
    /// title+0x18850d / +0x2474b6d: its owner and stamp.
    pub fn owner(&self, at: u64, owner: u64, stamp: u32) {
        self.with(at, |m| m.entry(at).or_default().owner = Some((owner, stamp)));
    }
    /// title+0x4e9b4f2 / +0x50b89df: a block's end node, which has no next.
    pub fn end(&self, at: u64, owner: u64, stamp: u32) {
        self.with(at, |m| {
            m.insert(at, Node { next: Some(0), owner: Some((owner, stamp)) });
        });
    }
    /// The walk's first read: owner and stamp.
    pub fn read(&self, at: u64) -> Option<(u64, u32)> {
        self.with(at, |m| m.get(&at).and_then(|n| n.owner))
    }
    /// The walk's second read: the next; the node is walked and goes.
    pub fn take_next(&self, at: u64) -> Option<u64> {
        self.with(at, |m| m.remove(&at).and_then(|n| n.next))
    }
    pub fn len(&self) -> usize {
        self.shards.iter().map(|s| s.lock().map_or(0, |g| g.as_ref().map_or(0, HashMap::len))).sum()
    }
}

/// A fixed-size pool's free links (class of vtable title+0x61d17f0): `next[i]` is the address
/// the title keeps in element `i`'s first qword (0 for none).
pub(crate) struct PoolTable {
    pub base: u64,
    pub element: u64,
    pub count: u64,
    next: Box<[AtomicU64]>,
}

/// More elements than this and no table is kept (the pools read are far smaller).
pub(crate) const POOL_MAX: u64 = 1 << 22;

impl PoolTable {
    /// As title+0x15dd8c0 builds it: each element's link the next one's address, the last 0.
    pub fn chain(base: u64, element: u64, count: u64) -> Option<Self> {
        if base == 0 || element < 8 || count == 0 || count > POOL_MAX {
            return None;
        }
        let next = (0..count).map(|i| AtomicU64::new(if i + 1 < count { base + (i + 1) * element } else { 0 })).collect();
        Some(PoolTable { base, element, count, next })
    }
    pub fn index_of(&self, address: u64) -> Option<usize> {
        let off = address.checked_sub(self.base)?;
        (off % self.element == 0 && off / self.element < self.count).then(|| (off / self.element) as usize)
    }
    pub fn link(&self, address: u64) -> Option<u64> {
        Some(self.next[self.index_of(address)?].load(Relaxed))
    }
    pub fn set_link(&self, address: u64, link: u64) -> bool {
        self.index_of(address).map(|i| self.next[i].store(link, Relaxed)).is_some()
    }
}

/// The pools in the buffer, by their object's address.
pub(crate) struct Pools {
    map: RwLock<Option<HashMap<u64, Arc<PoolTable>>>>,
}

impl Pools {
    pub const fn new() -> Self {
        Pools { map: RwLock::new(None) }
    }
    pub fn get(&self, object: u64) -> Option<Arc<PoolTable>> {
        self.map.read().ok()?.as_ref()?.get(&object).cloned()
    }
    pub fn set(&self, object: u64, table: Option<PoolTable>) {
        let mut g = self.map.write().unwrap_or_else(|p| p.into_inner());
        let m = g.get_or_insert_with(HashMap::new);
        match table {
            Some(t) => {
                m.insert(object, Arc::new(t));
            }
            None => {
                m.remove(&object);
            }
        }
    }
    pub fn len(&self) -> usize {
        self.map.read().map_or(0, |g| g.as_ref().map_or(0, HashMap::len))
    }
}

/// A material's slot block made again from what the processor keeps (as title+0x249a790 makes
/// it): `words` dwords, zero but where parameter `u`'s position `table[u]` (not `0xff`) holds
/// `value(u)`. `None` if a position lies past the block (the title would write past it).
pub(crate) fn slots(words: usize, table: &[u8], mut value: impl FnMut(usize) -> u32) -> Option<Vec<u32>> {
    let mut out = vec![0u32; words];
    for (u, &pos) in table.iter().enumerate() {
        if pos == 0xff {
            continue;
        }
        *out.get_mut(pos as usize)? = value(u);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
    }

    // ---- The title's slab as read (title+0x4f3f960, +0x5244d50), links in a byte image: the
    // oracle the table is checked against.
    fn after_pop(old: u64, next: u32) -> u64 {
        (next as u64 & 0x1ffff) | (old.wrapping_add(0x2_0000) & 0x3_fffe_0000) | (old & 0xffff_fffc_0000_0000)
    }
    fn after_push(old: u64, idx: u32) -> u64 {
        (old & 0xffff_fffc_0000_0000).wrapping_add(0x4_0000_0000) + ((old.wrapping_add(0x3_fffe_0000) & 0x3_fffe_0000) | (idx as u64 & 0x1ffff))
    }
    struct TitleSlab {
        mem: Vec<u8>,
        size: u32,
        head: u64,
        flags: Vec<u8>,
    }
    impl TitleSlab {
        fn new(size: u32, count: u32) -> Self {
            let mut s = TitleSlab { mem: vec![0; (size * count) as usize], size, head: 0, flags: vec![0; count as usize] };
            for i in 0..count {
                s.store(i, if i + 1 < count { i + 1 } else { END });
            }
            s
        }
        fn store(&mut self, i: u32, v: u32) {
            let o = (i * self.size) as usize;
            self.mem[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        fn load(&self, i: u32) -> u32 {
            let o = (i * self.size) as usize;
            u32::from_le_bytes(self.mem[o..o + 4].try_into().unwrap())
        }
        /// The pop with its load from memory (the title's) or from `table` (ours).
        fn pop(&mut self, table: Option<&SlabTable>) -> Option<u32> {
            if (!self.head & 0x1ffff) == 0 {
                return None;
            }
            let idx = (self.head & 0x1ffff) as u32;
            let link = match table {
                Some(t) => t.link(idx).unwrap(),
                None => self.load(idx),
            };
            self.head = after_pop(self.head, link & 0x1ffff);
            self.flags[idx as usize] |= 1;
            Some(idx)
        }
        /// The push; `told` gets what the title stores (the hook at title+0x5244e6d).
        fn push(&mut self, idx: u32, told: impl FnOnce(u32, u32)) {
            if self.flags[idx as usize] & 1 == 0 {
                return;
            }
            self.flags[idx as usize] &= 0xfe;
            let v = (self.head & 0x1ffff) as u32;
            told(idx, v);
            self.store(idx, v);
            self.head = after_push(self.head, idx);
        }
    }

    /// Two slabs from one state: one pops with the title's loads from memory, the other with the
    /// table's (fed only by what the push hook is told). Every answer and every head the same,
    /// and the table equal to memory at every pop: what `check` mode compares in a run.
    #[test]
    fn the_slab_table_gives_the_title_s_links() {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15);
        for &(size, count) in &[(0x1a0u32, 300u32), (0x30, 64), (8, 1), (0x62c, 17)] {
            let table = SlabTable::fresh(0x7000_0000, size, count).unwrap();
            let mut title = TitleSlab::new(size, count);
            let mut ours = TitleSlab::new(size, count);
            let mut held = Vec::new();
            for _ in 0..30_000 {
                if r.next() % 3 != 0 {
                    let a = title.pop(None);
                    let b = ours.pop(Some(&table));
                    assert_eq!(a, b);
                    if let Some(i) = a {
                        assert_eq!(table.link(i), Some(title.load(i) & 0x1ffff), "table and memory agree at the pop");
                        held.push(i);
                    }
                } else if !held.is_empty() {
                    let i = held.swap_remove(r.next() as usize % held.len());
                    title.push(i, |_, _| {});
                    ours.push(i, |idx, v| assert!(table.set_link(idx, v)));
                }
                assert_eq!(title.head, ours.head);
            }
        }
    }

    #[test]
    fn slab_tables_are_made_once_per_object_and_refuse_what_the_title_leaves_unset() {
        let slabs = Slabs::new();
        let mut made = 0;
        let a = slabs.get(0x1000, || {
            made += 1;
            SlabTable::fresh(0x7000, 0x40, 10)
        });
        assert!(a.is_some());
        assert!(slabs.get(0x1000, || unreachable!()).is_some(), "the same object: the same table");
        assert_eq!(made, 1);
        assert!(slabs.get(0x2000, || None).is_none(), "not fresh when first seen: no table, for good");
        assert!(slabs.get(0x2000, || SlabTable::fresh(1, 1, 1)).is_none());
        assert_eq!(slabs.known(), (2, 1));
        assert!(SlabTable::fresh(0x7000, 0x40, SLAB_MAX).is_none());
        let t = SlabTable::fresh(0x7000, 0x40, 4).unwrap();
        assert_eq!(t.index_of(0x7000 + 3 * 0x40), Some(3));
        assert_eq!(t.index_of(0x7000 + 4 * 0x40), None);
        assert_eq!(t.index_of(0x7001), None);
        assert_eq!((t.link(2), t.link(3), t.link(4)), (Some(3), Some(END), None));
    }

    #[test]
    fn slabs_from_many_threads_find_one_table_each() {
        static SLABS: Slabs = Slabs::new();
        let made = std::sync::Arc::new(AtomicU64::new(0));
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let made = made.clone();
                std::thread::spawn(move || {
                    for k in 0..25u64 {
                        let obj = 0x10_0000 + ((k + t) % 25) * 0x30;
                        let table = SLABS.get(obj, || {
                            made.fetch_add(1, Relaxed);
                            SlabTable::fresh(obj << 8, 0x40, 8)
                        });
                        assert_eq!(table.unwrap().base, obj << 8);
                    }
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(made.load(Relaxed), 25);
        assert_eq!(SLABS.known(), (25, 25));
    }

    /// The walk of title+0x4e9b480 over nodes the creators told: owner and stamp, then next,
    /// head first; the end node has no next; a walked node is gone.
    #[test]
    fn nodes_are_read_back_as_they_were_told() {
        let n = Nodes::new();
        n.link(0x5000, 0); // the first node of a block's list
        n.owner(0x5000, 0xa0, 1);
        n.link(0x4fe8, 0x5000); // a second, pushed in front
        n.owner(0x4fe8, 0xb0, 2);
        let mut at = 0x4fe8;
        let mut seen = Vec::new();
        while at != 0 {
            seen.push(n.read(at).unwrap());
            at = n.take_next(at).unwrap();
        }
        assert_eq!(seen, vec![(0xb0, 2), (0xa0, 1)]);
        assert_eq!(n.len(), 0);
        n.end(0x1_ffe8, 0xc0, 3);
        assert_eq!((n.read(0x1_ffe8), n.take_next(0x1_ffe8)), (Some((0xc0, 3)), Some(0)));
        assert_eq!(n.read(0x1234), None, "never told: the hook goes to memory and counts it");
        n.link(0x6000, 7);
        assert_eq!(n.read(0x6000), None, "owner not told yet");
    }

    /// The title's pool as read (title+0x15dd8c0, +0x1377e0, +0x4ea5b80), links in a byte image,
    /// against the table fed only by the give-back hook.
    #[test]
    fn the_pool_table_gives_the_title_s_links() {
        let (base, el, count) = (0x3616_0000u64, 0x1e0u64, 40u64);
        let table = PoolTable::chain(base, el, count).unwrap();
        let mut mem = vec![0u8; (el * count) as usize];
        let w = |mem: &mut Vec<u8>, a: u64, v: u64| {
            let o = (a - base) as usize;
            mem[o..o + 8].copy_from_slice(&v.to_le_bytes());
        };
        let r64 = |mem: &Vec<u8>, a: u64| u64::from_le_bytes(mem[(a - base) as usize..(a - base) as usize + 8].try_into().unwrap());
        for i in 0..count {
            w(&mut mem, base + i * el, if i + 1 < count { base + (i + 1) * el } else { 0 });
        }
        let (mut head, mut free) = (base, count);
        let mut held = Vec::new();
        let mut r = Rng(5);
        for _ in 0..20_000 {
            if r.next() % 2 == 0 && free > 0 {
                let link = r64(&mem, head);
                assert_eq!(table.link(head), Some(link));
                held.push(head);
                head = link;
                free -= 1;
            } else if !held.is_empty() {
                let p = held.swap_remove(r.next() as usize % held.len());
                assert!(table.set_link(p, head));
                w(&mut mem, p, head);
                head = p;
                free += 1;
            }
        }
        assert_eq!(table.link(base + 1), None);
        assert!(PoolTable::chain(base, el, 0).is_none());
        let one = PoolTable::chain(base, el, 1).unwrap();
        assert_eq!(one.link(base), Some(0), "one element: its link is 0, as title+0x15dd8f0 leaves it");
        let pools = Pools::new();
        pools.set(0x99, PoolTable::chain(base, el, 2));
        assert_eq!(pools.get(0x99).unwrap().count, 2);
        pools.set(0x99, None);
        assert!(pools.get(0x99).is_none());
    }

    #[test]
    fn a_slot_block_made_again_is_zero_but_where_a_parameter_lies() {
        let table = [2u8, 0xff, 0, 3];
        assert_eq!(slots(4, &table, |u| 100 + u as u32), Some(vec![102, 0, 100, 103]));
        assert_eq!(slots(3, &table, |u| u as u32), None, "position 3 lies past a block of 3");
        assert_eq!(slots(2, &[], |_| 1), Some(vec![0, 0]));
    }
}
