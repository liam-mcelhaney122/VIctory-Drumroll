//! The views a record names by a number: the table of entries (views of
//! resource objects and samplers; with `VICTORY_VIEW_INLINE=0` every view)
//! and the shapes of views of placed memory (`super`'s record words).
//!
//! Until 2026-11-28 both lay in one table under one reader-writer lock, taken
//! shared for every view written and every record resolved and alone for
//! every view or shape not seen before. Measured: the title's threads spent
//! 35.6 ms a frame in our descriptor writes, 19.5 ms of it waiting for that
//! lock (the owned buffer's run 25), and the table held 695,735 shapes after
//! one film (run `bh-s6`: about one placed view in 44 is of a shape not seen
//! before, so some hundred writes a frame took the lock alone while nine
//! threads asked for it shared).
//!
//! Now:
//! - **A thread's front.** Each thread keeps the views and shapes it last
//!   asked for. A known view or shape is answered there and takes no lock at
//!   all; whether an entry is still its view's is one load of the entry's
//!   generation.
//! - **Shards.** What the front does not have is asked of one of 64 shards
//!   (by the hash's top bits), each under a lock of its own; an entry's or a
//!   shape's number holds its shard in its low six bits. A view or shape not
//!   seen before is put in under that one shard's lock.
//! - **Generations without a lock.** An entry's generation lies in a cell of
//!   its own that never moves (chunks made as the shard grows, never freed):
//!   0 while the entry holds no view (never made, or its resource released),
//!   else the generation its records carry. It is set after the view is in
//!   its place and cleared before the entry is given out again, both under
//!   the shard's lock, so under that lock a generation found is the view's.
//!
//! `VICTORY_VIEWS_FRONT=0` (or its phase of `VICTORY_AB`) keeps the traffic
//! of the lock of before for comparison: the fronts are not used and every
//! look takes one reader-writer lock shared, every new view, new shape and
//! release takes it alone, around the same shards. Nothing depends on that
//! lock: the shards order themselves. In that form a view of placed memory
//! in the reservation the owned buffer's redirect moved is a table entry
//! again (`super::placed_field`), each one new and put in with the lock
//! taken alone, as before; what the phase leaves out of the old cost is the
//! old table's size (one tree of 10 to 12 million views against 64 hash maps),
//! so its waits are a lower bound of the old form's. Records written in
//! either form are read in both.

use super::{GENERATIONS, SHAPES, Shape, View};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::atomic::{
    AtomicPtr, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

// ---------------------------------------------------------------------------
// Hashes.

/// A hash of whole words (a view is up to 31 of them): one multiplication a
/// word, mixed once at the end.
#[derive(Default)]
pub(super) struct Words(u64);

impl Hasher for Words {
    fn finish(&self) -> u64 {
        let h = self.0;
        let h = (h ^ (h >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        h ^ (h >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.write_u64(u64::from_le_bytes(chunk.try_into().expect("eight bytes")));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.write_u64(u64::from_le_bytes(last));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n.into());
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n.into());
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}

/// A hash that is the one number written to it (a key hashed already).
#[derive(Default)]
struct Passed(u64);

impl Hasher for Passed {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0 << 8 | u64::from(b);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

fn hash_of<T: Hash>(value: &T) -> u64 {
    let mut hash = Words(0x243F_6A88_85A3_08D3);
    value.hash(&mut hash);
    hash.finish()
}

/// Shards of either table; a number's low bits name its shard.
const SHARD_BITS: u32 = 6;
const PARTS: usize = 1 << SHARD_BITS;

fn part_of(hash: u64) -> usize {
    (hash >> (64 - SHARD_BITS)) as usize
}

/// A front's slot for `hash` (`slots`: a power of two).
fn slot(hash: u64, slots: usize) -> usize {
    (hash >> 20) as usize & (slots - 1)
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// The lock of before, for comparison.

static OLD: RwLock<()> = RwLock::new(());

#[cfg(test)]
thread_local! {
    /// A test's thread takes the lock of before and no front.
    pub(super) static TEST_OLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the traffic of the lock of before is kept (see the module).
fn old() -> bool {
    #[cfg(test)]
    if TEST_OLD.get() {
        return true;
    }
    #[cfg(windows)]
    {
        !crate::toggled!("VICTORY_VIEWS_FRONT")
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn shared() -> RwLockReadGuard<'static, ()> {
    OLD.read().unwrap_or_else(|e| e.into_inner())
}

fn alone() -> RwLockWriteGuard<'static, ()> {
    OLD.write().unwrap_or_else(|e| e.into_inner())
}

/// Whether the form of before is kept for comparison: its lock's traffic
/// here, and in `super` a view of placed memory in the moved reservation
/// written as a table entry (each one a new entry put in with the lock taken
/// alone: what the title's threads waited for in the owned buffer's run 25).
pub(super) fn of_before() -> bool {
    old()
}

/// The lock of before held shared while several records are looked at, where
/// its traffic is kept.
pub(super) fn held() -> Option<RwLockReadGuard<'static, ()>> {
    old().then(shared)
}

// ---------------------------------------------------------------------------
// Counts (a thread's own, added up now and then: one shared counter written
// by five threads at every view was itself a line all of them waited for).

/// Placed views named by a shape; of them answered by the thread's front; new
/// shapes; views asked as entries; of them answered by the front; new
/// entries; records resolved to an entry's view; of them by the front; shape
/// numbers resolved; of them by the front; constant buffer views named whole;
/// placed views the title made with padding that was not zero.
const COUNTS: usize = 12;
const PLACED: usize = 0;
const PLACED_FRONT: usize = 1;
const SHAPE_NEW: usize = 2;
const ENTRY: usize = 3;
const ENTRY_FRONT: usize = 4;
const ENTRY_NEW: usize = 5;
const VIEW: usize = 6;
const VIEW_FRONT: usize = 7;
const NUMBERED: usize = 8;
const NUMBERED_FRONT: usize = 9;
const CONSTANT: usize = 10;
const PADDED: usize = 11;

static SUMS: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

fn count(what: usize) {
    let counted = FRONT.try_with(|front| {
        let Ok(mut front) = front.try_borrow_mut() else { return false };
        front.counts[what] += 1;
        front.laps += 1;
        if front.laps >= 512 {
            front.laps = 0;
            for (sum, n) in SUMS.iter().zip(front.counts.iter_mut()) {
                if *n != 0 {
                    sum.fetch_add(std::mem::take(n), Relaxed);
                }
            }
        }
        true
    });
    if counted != Ok(true) {
        SUMS[what].fetch_add(1, Relaxed);
    }
}

/// A constant buffer view was named whole in its record (for the memory line).
pub(super) fn constant_named() {
    count(CONSTANT);
}

/// The title made a placed view whose descriptions' padding was not zero
/// (`super::tidy_placed`).
pub(super) fn padded() {
    count(PADDED);
}

// ---------------------------------------------------------------------------
// A thread's front.

const FRONT_ENTRIES: usize = 512;
const FRONT_VIEWS: usize = 2048;
const FRONT_SHAPES: usize = 1024;
const FRONT_NUMBERED: usize = 1024;

/// What this thread last asked for (each table made at its first use).
struct Front {
    /// A view written: its entry and generation.
    entries: Vec<Option<(View, [u32; 2])>>,
    /// An entry resolved: its number, generation and view.
    views: Vec<Option<(u32, u32, View)>>,
    /// A placed view's shape: its number.
    shapes: Vec<Option<(Shape, u32)>>,
    /// A shape's number resolved.
    numbered: Vec<Option<(u32, Shape)>>,
    counts: [u64; COUNTS],
    laps: u32,
}

thread_local! {
    static FRONT: RefCell<Front> = const {
        RefCell::new(Front { entries: Vec::new(), views: Vec::new(), shapes: Vec::new(), numbered: Vec::new(), counts: [0; COUNTS], laps: 0 })
    };
}

/// With this thread's front (`None`: the thread is ending, or the front is
/// in use further up this thread's stack).
fn front<R>(with: impl FnOnce(&mut Front) -> R) -> Option<R> {
    FRONT.try_with(|front| front.try_borrow_mut().ok().map(|mut front| with(&mut front))).ok().flatten()
}

impl Front {
    fn entry(&self, hash: u64, view: &View) -> Option<[u32; 2]> {
        let (kept, words) = self.entries.get(slot(hash, FRONT_ENTRIES))?.as_ref()?;
        // (Still the view's entry: its generation, read without a lock.)
        (kept == view && live(words[0], words[1])).then_some(*words)
    }

    fn keep_entry(&mut self, hash: u64, view: View, words: [u32; 2]) {
        if words[1] == 0 {
            return;
        }
        if self.entries.is_empty() {
            self.entries.resize_with(FRONT_ENTRIES, || None);
        }
        self.entries[slot(hash, FRONT_ENTRIES)] = Some((view, words));
    }

    /// (An entry's number and generation name one view for good: the caller
    /// has found the generation current.)
    fn view(&self, i: u32, generation: u32) -> Option<View> {
        match self.views.get(slot(hash_of(&i), FRONT_VIEWS))?.as_ref()? {
            (at, of, view) if *at == i && *of == generation => Some(view.clone()),
            _ => None,
        }
    }

    fn keep_view(&mut self, i: u32, generation: u32, view: &View) {
        if self.views.is_empty() {
            self.views.resize_with(FRONT_VIEWS, || None);
        }
        self.views[slot(hash_of(&i), FRONT_VIEWS)] = Some((i, generation, view.clone()));
    }

    fn shape(&self, hash: u64, shape: &Shape) -> Option<u32> {
        let (kept, number) = self.shapes.get(slot(hash, FRONT_SHAPES))?.as_ref()?;
        (kept == shape).then_some(*number)
    }

    fn keep_shape(&mut self, hash: u64, shape: &Shape, number: u32) {
        if self.shapes.is_empty() {
            self.shapes.resize_with(FRONT_SHAPES, || None);
        }
        self.shapes[slot(hash, FRONT_SHAPES)] = Some((*shape, number));
    }

    fn numbered(&self, number: u32) -> Option<Shape> {
        match self.numbered.get(slot(hash_of(&number), FRONT_NUMBERED))?.as_ref()? {
            (at, shape) if *at == number => Some(*shape),
            _ => None,
        }
    }

    fn keep_numbered(&mut self, number: u32, shape: &Shape) {
        if self.numbered.is_empty() {
            self.numbered.resize_with(FRONT_NUMBERED, || None);
        }
        self.numbered[slot(hash_of(&number), FRONT_NUMBERED)] = Some((number, *shape));
    }
}

// ---------------------------------------------------------------------------
// The entries.

const CHUNK_BITS: u32 = 12;
const CHUNK: usize = 1 << CHUNK_BITS;
/// Chunks of generations a shard can have: 2^20 entries a shard (the whole
/// table held 9,536 after one film, run `bh-s6`).
const CHUNKS: usize = 256;

/// The generations of a shard's entries, in chunks that are never freed.
struct Cells([AtomicPtr<AtomicU32>; CHUNKS]);

static GENERATION: [Cells; PARTS] = [const { Cells([const { AtomicPtr::new(std::ptr::null_mut()) }; CHUNKS]) }; PARTS];

fn split(number: u32) -> (usize, usize) {
    (number as usize & (PARTS - 1), (number >> SHARD_BITS) as usize)
}

/// The generation cell of entry `i`, if its chunk was ever made.
fn cell(i: u32) -> Option<&'static AtomicU32> {
    let (part, local) = split(i);
    let chunk = GENERATION[part].0.get(local >> CHUNK_BITS)?.load(Acquire);
    // SAFETY: a chunk of `CHUNK` cells, leaked when it was made.
    (!chunk.is_null()).then(|| unsafe { &*chunk.add(local & (CHUNK - 1)) })
}

/// [`cell`], its chunk made if it is not there (under the shard's lock).
/// `None`: the shard is full.
fn cell_made(part: usize, local: usize) -> Option<&'static AtomicU32> {
    let place = GENERATION[part].0.get(local >> CHUNK_BITS)?;
    let mut chunk = place.load(Acquire);
    if chunk.is_null() {
        let made: Box<[AtomicU32]> = (0..CHUNK).map(|_| AtomicU32::new(0)).collect();
        chunk = Box::leak(made).as_mut_ptr();
        place.store(chunk, Release);
    }
    // SAFETY: as in `cell`.
    Some(unsafe { &*chunk.add(local & (CHUNK - 1)) })
}

/// Whether entry `i` holds a view under `generation` now.
fn live(i: u32, generation: u32) -> bool {
    generation != 0 && cell(i).is_some_and(|cell| cell.load(Acquire) == generation)
}

struct Part {
    /// Each entry's view (what a freed one held last).
    list: Vec<View>,
    index: HashMap<View, u32, BuildHasherDefault<Words>>,
    /// Entries free for reuse, each with the generation its next view gets.
    free: Vec<(u32, u32)>,
}

static PART: [Mutex<Part>; PARTS] = [const { Mutex::new(Part { list: Vec::new(), index: HashMap::with_hasher(BuildHasherDefault::new()), free: Vec::new() }) }; PARTS];

type ByResource = HashMap<usize, Vec<u32>, BuildHasherDefault<Words>>;

/// Entries naming each resource, in shards by the resource. (Locked inside a
/// shard of the entries when an entry is made, and alone at a release: never
/// the other way round.)
static BY_RESOURCE: [Mutex<ByResource>; PARTS] = [const { Mutex::new(HashMap::with_hasher(BuildHasherDefault::new())) }; PARTS];

/// Words no record's view answers to: a shard that is full.
const NO_ENTRY: [u32; 2] = [u32::MAX, 0];

/// The record words of `view` as a table entry: its entry (a new or a freed
/// one if the view is not there yet) and that entry's generation.
pub(super) fn entry(view: View) -> [u32; 2] {
    let hash = hash_of(&view);
    let part = part_of(hash);
    count(ENTRY);
    if old() {
        // The lock of before: shared for the look, alone for a new entry.
        let found = {
            let _shared = shared();
            find(part, &view)
        };
        return found.unwrap_or_else(|| {
            let _alone = alone();
            make(part, &view)
        });
    }
    if let Some(words) = front(|front| front.entry(hash, &view)).flatten() {
        count(ENTRY_FRONT);
        return words;
    }
    let words = make(part, &view);
    front(|front| front.keep_entry(hash, view, words));
    words
}

fn numbered(part: usize, local: u32) -> u32 {
    local << SHARD_BITS | part as u32
}

fn find(part: usize, view: &View) -> Option<[u32; 2]> {
    let table = lock(&PART[part]);
    let i = numbered(part, *table.index.get(view)?);
    Some([i, cell(i)?.load(Acquire)])
}

fn make(part: usize, view: &View) -> [u32; 2] {
    let mut table = lock(&PART[part]);
    if let Some(&local) = table.index.get(view) {
        let i = numbered(part, local);
        return [i, cell(i).map_or(0, |cell| cell.load(Acquire))];
    }
    let (local, generation, cell) = match table.free.pop() {
        Some((local, next)) => {
            let Some(cell) = cell(numbered(part, local)) else { return NO_ENTRY };
            table.list[local as usize] = view.clone();
            (local, next, cell)
        }
        None => {
            let local = table.list.len();
            let Some(cell) = cell_made(part, local) else {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| tracing::error!(part, "the views table: a shard is full; its further views show nothing"));
                return NO_ENTRY;
            };
            table.list.push(view.clone());
            (local as u32, 1, cell)
        }
    };
    let i = numbered(part, local);
    for resource in view.resources().into_iter().filter(|&r| r != 0) {
        lock(&BY_RESOURCE[part_of(hash_of(&resource))]).entry(resource).or_default().push(i);
    }
    table.index.insert(view.clone(), local);
    // (After the view is in its place: whoever finds the generation finds it.)
    cell.store(generation, Release);
    drop(table);
    count(ENTRY_NEW);
    [i, generation]
}

/// The view of entry `i` if `generation` is still its own.
pub(super) fn entry_view(i: u32, generation: u32) -> Option<View> {
    let old = old();
    let _shared = old.then(shared);
    let cell = cell(i)?;
    if generation == 0 || cell.load(Acquire) != generation {
        return None;
    }
    count(VIEW);
    if !old && let Some(view) = front(|front| front.view(i, generation)).flatten() {
        count(VIEW_FRONT);
        return Some(view);
    }
    let (part, local) = split(i);
    let view = {
        let table = lock(&PART[part]);
        // (Under the shard's lock the generation and the view are one entry's.)
        if cell.load(Acquire) != generation {
            return None;
        }
        table.list.get(local)?.clone()
    };
    if !old {
        front(|front| front.keep_view(i, generation, &view));
    }
    Some(view)
}

/// Whether entry `i` holds a view under `generation` now (no lock).
pub(super) fn entry_live(i: u32, generation: u32) -> bool {
    live(i, generation)
}

/// One release at a time (`super::forget`'s count and its ring have one
/// writer).
static RELEASING: Mutex<()> = Mutex::new(());

/// The title released `resource`: the entries naming it hold no view from
/// here on, and their next views get another generation. `counted` is called
/// after that, under the releases' lock, if the resource had views.
pub(super) fn released(resource: usize, counted: impl FnOnce()) {
    let _alone = old().then(alone);
    let _one = lock(&RELEASING);
    let Some(entries) = lock(&BY_RESOURCE[part_of(hash_of(&resource))]).remove(&resource) else {
        return;
    };
    for i in entries {
        let (part, local) = split(i);
        let mut table = lock(&PART[part]);
        let Some(view) = table.list.get(local).cloned() else { continue };
        // Entries freed through a view's other resource may hold another
        // view by now.
        if table.index.get(&view) != Some(&(local as u32)) || !view.resources().contains(&resource) {
            continue;
        }
        let Some(cell) = cell(i) else { continue };
        table.index.remove(&view);
        // (Below the bits that say a record is no table entry, and above 0.)
        let next = ((cell.load(Acquire) + 1) & GENERATIONS).max(1);
        cell.store(0, Release);
        // The view's other resource (a counter) keeps a stale entry, which
        // its own release skips.
        table.free.push((local as u32, next));
    }
    counted();
}

// ---------------------------------------------------------------------------
// The shapes of placed views.

/// Shapes a shard can hold: all of them together are what a record's 22 bits
/// can number.
const SHAPES_A_PART: usize = SHAPES >> SHARD_BITS;

struct ShapePart {
    list: Vec<Shape>,
    /// By the shape's hash (the shape itself is in the list: 116 bytes once,
    /// not twice; the table held 695,735 of them after one film).
    index: HashMap<u64, u32, BuildHasherDefault<Passed>>,
}

static SHAPE_PART: [Mutex<ShapePart>; PARTS] = [const { Mutex::new(ShapePart { list: Vec::new(), index: HashMap::with_hasher(BuildHasherDefault::new()) }) }; PARTS];
/// Shapes each shard holds (what a number is known by, without a lock).
static SHAPE_COUNT: [AtomicU32; PARTS] = [const { AtomicU32::new(0) }; PARTS];

/// The number of `shape`, a new one if it is not there yet. `None`: its
/// shard is full, or holds another shape of the same 64-bit hash (the view
/// is then a table entry).
pub(super) fn shape_number(shape: &Shape) -> Option<u32> {
    let hash = hash_of(shape);
    let part = part_of(hash);
    count(PLACED);
    if old() {
        let known = {
            let _shared = shared();
            shape_find(part, hash, shape)
        };
        return known.or_else(|| {
            let _alone = alone();
            shape_make(part, hash, shape)
        });
    }
    if let Some(number) = front(|front| front.shape(hash, shape)).flatten() {
        count(PLACED_FRONT);
        return Some(number);
    }
    let number = shape_make(part, hash, shape)?;
    front(|front| front.keep_shape(hash, shape, number));
    Some(number)
}

fn shape_find(part: usize, hash: u64, shape: &Shape) -> Option<u32> {
    let table = lock(&SHAPE_PART[part]);
    let &local = table.index.get(&hash)?;
    (table.list[local as usize] == *shape).then(|| numbered(part, local))
}

fn shape_make(part: usize, hash: u64, shape: &Shape) -> Option<u32> {
    let mut table = lock(&SHAPE_PART[part]);
    if let Some(&local) = table.index.get(&hash) {
        return (table.list[local as usize] == *shape).then(|| numbered(part, local));
    }
    if table.list.len() >= SHAPES_A_PART {
        return None;
    }
    let local = table.list.len() as u32;
    table.list.push(*shape);
    table.index.insert(hash, local);
    // (After the shape is in its place.)
    SHAPE_COUNT[part].store(local + 1, Release);
    drop(table);
    count(SHAPE_NEW);
    #[cfg(feature = "diagnostics")]
    varies::seen(shape);
    Some(numbered(part, local))
}

/// The shape numbered `number`.
pub(super) fn shape_at(number: u32) -> Option<Shape> {
    let old = old();
    let _shared = old.then(shared);
    if !shape_known(number) {
        return None;
    }
    count(NUMBERED);
    if !old && let Some(shape) = front(|front| front.numbered(number)).flatten() {
        count(NUMBERED_FRONT);
        return Some(shape);
    }
    let (part, local) = split(number);
    let shape = *lock(&SHAPE_PART[part]).list.get(local)?;
    if !old {
        front(|front| front.keep_numbered(number, &shape));
    }
    Some(shape)
}

/// Whether `number` names a shape (no lock).
pub(super) fn shape_known(number: u32) -> bool {
    let (part, local) = split(number);
    (local as u64) < u64::from(SHAPE_COUNT[part].load(Acquire))
}

// ---------------------------------------------------------------------------
// For the lines.

/// For the memory line: entries, those free, the bytes the tables hold (an
/// estimate), entries that are constant buffer views, entries that are views
/// of placed memory, shapes, and the views named whole since the start
/// (constant buffer views, views of placed memory).
#[cfg(all(windows, feature = "diagnostics"))]
pub(super) fn kept() -> [u64; 8] {
    let each = size_of::<View>() as u64;
    let shape = size_of::<Shape>() as u64;
    let (mut entries, mut free, mut bytes, mut constants, mut placed, mut shapes) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for part in &PART {
        let table = lock(part);
        entries += table.list.len() as u64;
        free += table.free.len() as u64;
        bytes += table.list.capacity() as u64 * each + table.index.capacity() as u64 * (each + 5) + table.free.capacity() as u64 * 8;
        for view in &table.list {
            match view {
                View::Constant(..) => constants += 1,
                View::Placed(..) => placed += 1,
                _ => {}
            }
        }
    }
    for part in &SHAPE_PART {
        let table = lock(part);
        shapes += table.list.len() as u64;
        bytes += table.list.capacity() as u64 * shape + table.index.capacity() as u64 * 13;
    }
    [entries, free, bytes, constants, placed, shapes, SUMS[CONSTANT].load(Relaxed), SUMS[PLACED].load(Relaxed)]
}

/// The per-frame line of the views' writes and looks (diagnostics).
#[cfg(all(windows, feature = "diagnostics"))]
pub(super) fn line(frames: f64) {
    static LAST: Mutex<[u64; COUNTS]> = Mutex::new([0; COUNTS]);
    let now: [u64; COUNTS] = std::array::from_fn(|k| SUMS[k].load(Relaxed));
    let since = {
        let mut last = lock(&LAST);
        let since: [u64; COUNTS] = std::array::from_fn(|k| now[k].wrapping_sub(last[k]));
        *last = now;
        since
    };
    let per = |k: usize| since[k] as f64 / frames.max(1.0);
    let shapes: u64 = SHAPE_COUNT.iter().map(|n| u64::from(n.load(Relaxed))).sum();
    tracing::info!(
        "views table per frame (VICTORY_VIEWS_FRONT now {}; counts are added up every 512 of a thread): {:.0} placed views named by a shape, {:.0} of them answered by the thread's front, {:.1} of a shape not seen before ({} shapes kept); {:.0} views written as table entries, {:.0} answered by the front, {:.1} new entries; looks: {:.0} entries resolved, {:.0} by the front, {:.0} shape numbers resolved, {:.0} by the front; {:.0} constant buffer views named whole; {:.0} placed views made with padding that was not zero (VICTORY_VIEWS_PADDING now {})",
        if old() { "off: the lock of before" } else { "on" },
        per(PLACED),
        per(PLACED_FRONT),
        per(SHAPE_NEW),
        shapes,
        per(ENTRY),
        per(ENTRY_FRONT),
        per(ENTRY_NEW),
        per(VIEW),
        per(VIEW_FRONT),
        per(NUMBERED),
        per(NUMBERED_FRONT),
        per(CONSTANT),
        per(PADDED),
        if super::tidies() { "on: cleared" } else { "off: left as the title passed it" },
    );
    varies::line();
}

/// Which words of the shapes differ (`VICTORY_VIEWS_SHAPES=1`, diagnostics):
/// per word of a shape, the distinct values among the shapes not seen before,
/// counted up to 64. Says what makes one placed view in 44 a new shape.
#[cfg(feature = "diagnostics")]
mod varies {
    use super::{Shape, lock};
    use std::collections::HashSet;
    use std::hash::BuildHasherDefault;
    use std::sync::Mutex;

    const MOST: usize = 64;
    /// Per word (0: unordered; 1..15: the resource's description; 15..29: the
    /// view's without its address): the values seen and how many.
    static SEEN: Mutex<([[u32; MOST]; 29], [u8; 29], u64)> = Mutex::new(([[0; MOST]; 29], [0; 29], 0));
    /// The shapes not seen before by kind (a texture's read, a buffer's read,
    /// a texture's written, a buffer's written), and the buffers' shapes that
    /// are distinct without the buffer's size and the view's first element
    /// and count (their hashes): what would be left of them if a record
    /// carried those three numbers itself, as it carries the address.
    type Kinds = ([u64; 4], HashSet<u64, BuildHasherDefault<super::Passed>>);
    static KINDS: Mutex<Kinds> = Mutex::new(([0; 4], HashSet::with_hasher(BuildHasherDefault::new())));

    /// `D3D12_RESOURCE_DIMENSION_BUFFER`.
    const BUFFER: u32 = 1;

    fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("VICTORY_VIEWS_SHAPES").is_ok_and(|v| v.trim() == "1"))
    }

    pub(super) fn seen(shape: &Shape) {
        if !on() {
            return;
        }
        let words = std::iter::once(u32::from(shape.0)).chain(shape.1).chain(shape.2);
        let mut seen = lock(&SEEN);
        let (values, counts, shapes) = &mut *seen;
        *shapes += 1;
        for (k, word) in words.enumerate() {
            let n = usize::from(counts[k]);
            if n > MOST || values[k][..n.min(MOST)].contains(&word) {
                continue;
            }
            if n < MOST {
                values[k][n] = word;
            }
            counts[k] += 1;
        }
        drop(seen);
        let buffer = shape.1[0] == BUFFER;
        let mut kinds = lock(&KINDS);
        kinds.0[usize::from(shape.0) * 2 + usize::from(buffer)] += 1;
        if buffer {
            // (`Width`: the resource's words 4 and 5. `FirstElement` and
            // `NumElements`: the view's words 4 to 6 read, 2 to 4 written.)
            let mut alike = *shape;
            (alike.1[4], alike.1[5]) = (0, 0);
            let range = if shape.0 { 2..5 } else { 4..7 };
            alike.2[range].fill(0);
            kinds.1.insert(super::hash_of(&alike));
        }
    }

    pub(super) fn line() {
        if !on() {
            return;
        }
        let seen = lock(&SEEN);
        let (values, counts, shapes) = &*seen;
        let name = |k: usize| match k {
            0 => "unordered".to_string(),
            1..15 => format!("resource[{}]", k - 1),
            // (The view's words 10 and 11, its address, are not a shape's.)
            _ => format!("view[{}]", if k - 15 < 10 { k - 15 } else { k - 13 }),
        };
        let differing: Vec<String> = (0..29)
            .filter(|&k| counts[k] > 1)
            .map(|k| {
                let n = usize::from(counts[k]);
                let few = values[k][..n.min(6)].iter().map(|v| format!("{v:#x}")).collect::<Vec<_>>().join(" ");
                format!("{} {}{} ({few}{})", name(k), n.min(MOST), if n > MOST { " or more" } else { "" }, if n > 6 { " .." } else { "" })
            })
            .collect();
        tracing::info!("views table, the shapes not seen before since the start: {shapes}; distinct values by word (those with more than one; counted to {MOST}): {}", differing.join(", "));
        drop(seen);
        let kinds = lock(&KINDS);
        let [textures_read, buffers_read, textures_written, buffers_written] = kinds.0;
        tracing::info!(
            "views table, the shapes not seen before by kind since the start: {textures_read} of textures read, {buffers_read} of buffers read, {textures_written} of textures written, {buffers_written} of buffers written; the buffers' shapes without the buffer's size and the view's first element and count: {} distinct",
            kinds.1.len()
        );
    }
}

// ---------------------------------------------------------------------------
// For tests.

#[cfg(test)]
pub(super) fn count_entries(of: impl Fn(&View) -> bool) -> usize {
    PART.iter()
        .map(|part| {
            let table = lock(part);
            // (An entry that holds a view: in the index.)
            table.list.iter().enumerate().filter(|(local, view)| table.index.get(*view) == Some(&(*local as u32)) && of(view)).count()
        })
        .sum()
}

#[cfg(test)]
pub(super) fn count_shapes(of: impl Fn(&Shape) -> bool) -> usize {
    SHAPE_PART.iter().map(|part| lock(part).list.iter().filter(|shape| of(shape)).count()).sum()
}

#[cfg(test)]
mod tests {
    use super::super::{View, forget, placed_of, shape_of, view_at, words_for};
    use super::*;
    use std::sync::{Arc, Barrier};

    /// A resource description and a view description of a placed buffer view,
    /// as the title's look (run `bh-s6`'s sample), with `elements` and
    /// `address` set.
    fn placed(kind: u32, elements: u32, address: u64) -> View {
        let resource = [1, 0, 0, 0, elements * 64, 0, 1, 65537, 0, 1, 0, 1, 0, 0x7e57_0000 + kind];
        let desc = [0, 1, 5768, 0, 0, 0, elements, 64, 0, 0, address as u32, (address >> 32) as u32, 0, 0, 0, 0];
        View::Placed(false, resource, desc)
    }

    fn shader(resource: usize, k: u32) -> View {
        View::Shader(resource, Some([k, 4, 5768, 0, 0, 1, 0, 0, 0, 0]))
    }

    /// Several threads writing the same views get the same words for each;
    /// different views get different words; every thread resolves them; a
    /// release kills a resource's views and a view written again is a new
    /// generation. With the fronts, and with the lock of before.
    #[test]
    fn several_threads_recording_the_same_and_different_views() {
        for old in [false, true] {
            const THREADS: usize = 8;
            let base = if old { 0x5150_1000_0000usize } else { 0x5150_0000_0000 };
            let start = Arc::new(Barrier::new(THREADS));
            let threads: Vec<_> = (0..THREADS)
                .map(|t| {
                    let start = start.clone();
                    std::thread::spawn(move || {
                        TEST_OLD.set(old);
                        start.wait();
                        let mut shared_words = Vec::new();
                        let mut own_words = Vec::new();
                        for round in 0..3 {
                            for k in 0..64usize {
                                // The same for every thread: a view of a resource, a placed view.
                                let views = [shader(base + k * 0x100, k as u32), placed(1, 1 + k as u32, 0x3_0000_0000 + (round * 64 + k) as u64 * 0x100)];
                                for (n, view) in views.into_iter().enumerate() {
                                    let words = words_for(view.clone());
                                    assert_eq!(view_at(words[0], words[1]), Some(view), "resolved by the thread that wrote it");
                                    if n == 0 && round == 0 {
                                        shared_words.push(words);
                                    } else if n == 0 {
                                        assert_eq!(words, shared_words[k], "the same view, the same words");
                                    }
                                }
                                // This thread's own.
                                let view = shader(base + 0x10_0000 + (t * 64 + k) * 0x100, 7);
                                let words = words_for(view.clone());
                                assert_eq!(view_at(words[0], words[1]), Some(view));
                                if round == 0 {
                                    own_words.push(words);
                                } else {
                                    assert_eq!(words, own_words[k]);
                                }
                            }
                        }
                        (shared_words, own_words)
                    })
                })
                .collect();
            let got: Vec<_> = threads.into_iter().map(|t| t.join().expect("a thread")).collect();
            for (shared_words, _) in &got {
                assert_eq!(shared_words, &got[0].0, "every thread has the same words for the same views");
            }
            let mut all: Vec<[u32; 2]> = got.iter().flat_map(|(_, own)| own.iter().copied()).chain(got[0].0.iter().copied()).collect();
            let n = all.len();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), n, "different views, different words");
            // The same shape from every thread: one shape.
            TEST_OLD.set(old);
            assert_eq!(count_shapes(|s| s.1[13] == 0x7e57_0001), 64);
            // A release: the resource's view is dead for every thread (their
            // fronts hold it), and written again it is another record.
            let resource = base + 5 * 0x100;
            let before = got[0].0[5];
            assert_eq!(view_at(before[0], before[1]), Some(shader(resource, 5)));
            forget(resource);
            assert_eq!(view_at(before[0], before[1]), None, "dead after the release");
            let dead: Vec<_> = (0..4)
                .map(|_| {
                    std::thread::spawn(move || {
                        TEST_OLD.set(old);
                        view_at(before[0], before[1])
                    })
                })
                .collect();
            assert!(dead.into_iter().all(|t| t.join().expect("a thread").is_none()));
            let again = words_for(shader(resource, 5));
            assert_ne!(again, before, "a new record for the view written again");
            assert_eq!(view_at(again[0], again[1]), Some(shader(resource, 5)));
            assert_eq!(view_at(before[0], before[1]), None);
            TEST_OLD.set(false);
        }
    }

    /// A front's answer does not outlive the entry: the thread that wrote a
    /// view gets a new record for it after another thread's release.
    #[test]
    fn a_threads_front_follows_a_release_made_elsewhere() {
        let resource = 0x5151_0000_0000usize;
        let view = shader(resource, 3);
        let first = words_for(view.clone());
        assert_eq!(words_for(view.clone()), first, "from the front");
        std::thread::spawn(move || forget(resource)).join().expect("the release");
        assert_eq!(view_at(first[0], first[1]), None);
        let second = words_for(view.clone());
        assert_ne!(second, first);
        assert_eq!(view_at(second[0], second[1]), Some(view));
        // (The entry is used again: the same number, another generation.)
        assert_eq!(second[0], first[0]);
    }

    /// A shape's number resolves to the shape on any thread, and a number no
    /// shape has resolves to nothing.
    #[test]
    fn shape_numbers_resolve_on_every_thread() {
        let View::Placed(unordered, resource, desc) = placed(2, 9, 0x4_2000_0000) else { unreachable!() };
        let (shape, address) = shape_of(unordered, &resource, &desc);
        let number = shape_number(&shape).expect("a number");
        assert_eq!(shape_number(&shape), Some(number));
        assert_eq!(shape_at(number), Some(shape));
        let there = std::thread::spawn(move || (shape_number(&shape), shape_at(number))).join().expect("a thread");
        assert_eq!(there, (Some(number), Some(shape)));
        let [i, generation] = super::super::placed_words(number, address);
        assert_eq!(placed_of(i, generation), Some(View::Placed(unordered, resource, desc)));
        let (part, _) = split(number);
        assert!(!shape_known(numbered(part, (SHAPES_A_PART - 1) as u32)), "a number past the shard's shapes");
    }

    /// What a title thread executes for a placed view (`words_for`), with
    /// five threads writing at once and four resolving records beside them,
    /// one placed view in 44 of a shape not seen before (run `bh-s6`'s rate):
    /// nanoseconds a view by thread, with the fronts and with the lock of
    /// before. Then the same with the views' addresses in a reservation the
    /// owned buffer's redirect moved (past 1 TiB): named whole now, each a
    /// new table entry under the lock taken alone in the form of before
    /// (what the title's threads did in the owned buffer's runs 24 and 25,
    /// there in one tree of millions of keys; a quarter of the views, for
    /// the memory the entries take). Not a test of anything: run by name
    /// with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement: run alone, by name"]
    fn bench_placed_views_by_five_threads() {
        const WRITERS: usize = 5;
        const READERS: usize = 4;
        const VIEWS: usize = 400_000;
        const HOT: u32 = 256;
        // (64 GiB, what the record's bits can say of a moved reservation:
        // the views' addresses below lie up to 41 GiB into it. With one of
        // 4 GiB they lay outside it and were entries in both forms: 657 to
        // 1,430 ns a view by shards against 6,563 to 8,552 under the one
        // lock, measured 2026-11-28.)
        const MOVED: (u64, u64) = (0x182_9000_0000, 0x192_9000_0000);
        for (round, old, moved) in [(0u32, false, false), (1, true, false), (2, false, false), (3, true, false), (4, false, true), (5, true, true), (6, false, true), (7, true, true)] {
            let views = if moved { VIEWS / 4 } else { VIEWS };
            let base = if moved { MOVED.0 } else { 0 };
            if moved {
                super::super::TEST_MOVED.set(MOVED);
            }
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let start = Arc::new(Barrier::new(WRITERS + READERS));
            // Records for the readers: the hot shapes at some addresses.
            let records: Arc<Vec<[u32; 2]>> = Arc::new((0..HOT).map(|k| words_for(placed(0x100 + round, 1 + k, base + 0x5_0000_0000 + u64::from(k) * 0x1000))).collect());
            super::super::TEST_MOVED.set((0, 0));
            let readers: Vec<_> = (0..READERS)
                .map(|_| {
                    let (stop, start, records) = (stop.clone(), start.clone(), records.clone());
                    std::thread::spawn(move || {
                        TEST_OLD.set(old);
                        if moved {
                            super::super::TEST_MOVED.set(MOVED);
                        }
                        start.wait();
                        let mut looks = 0u64;
                        while !stop.load(Relaxed) {
                            for words in records.iter() {
                                assert!(view_at(words[0], words[1]).is_some());
                                looks += 1;
                            }
                        }
                        looks
                    })
                })
                .collect();
            let writers: Vec<_> = (0..WRITERS)
                .map(|t| {
                    let start = start.clone();
                    std::thread::spawn(move || {
                        TEST_OLD.set(old);
                        if moved {
                            super::super::TEST_MOVED.set(MOVED);
                        }
                        start.wait();
                        let began = std::time::Instant::now();
                        let mut sum = 0u64;
                        let mut state = 0x9E37_79B9u32.wrapping_mul(t as u32 + 1);
                        for n in 0..views {
                            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                            // (In the moved reservation: each thread's own
                            // part of it, so no two write one address.)
                            let address = base + 0x6_0000_0000 + (t as u64) * 0x1_0000_0000 * u64::from(moved) + (n as u64) * 0x40;
                            let view = if n % 44 == 43 {
                                // A shape nobody has seen: this thread's own count of elements.
                                placed(0x200 + round * 16 + t as u32, 0x1_0000 + n as u32, address)
                            } else {
                                placed(0x100 + round, 1 + (state >> 16) % HOT, address)
                            };
                            let words = words_for(std::hint::black_box(view));
                            sum = sum.wrapping_add(u64::from(words[0]));
                        }
                        (began.elapsed().as_nanos() as f64 / views as f64, sum)
                    })
                })
                .collect();
            let each: Vec<f64> = writers.into_iter().map(|t| t.join().expect("a writer").0).collect();
            let took = each.iter().cloned().fold(0.0, f64::max) * views as f64;
            stop.store(true, Relaxed);
            let looks: u64 = readers.into_iter().map(|t| t.join().expect("a reader")).sum();
            println!(
                "placed views{}, {} writers and {} readers at once, {}: ns a view by writer {:?}; the readers resolved {:.1} million records a second",
                if moved { " in the moved reservation" } else { "" },
                WRITERS,
                READERS,
                if old { "the form of before" } else { "fronts and shards" },
                each.iter().map(|ns| ns.round() as u64).collect::<Vec<_>>(),
                looks as f64 / took * 1000.0,
            );
        }
        // One thread alone, for what the path itself costs.
        for old in [false, true] {
            TEST_OLD.set(old);
            let began = std::time::Instant::now();
            for n in 0..VIEWS {
                let view = placed(0x300, 1 + (n as u32 * 7) % HOT, 0x7_0000_0000 + n as u64 * 0x40);
                std::hint::black_box(words_for(std::hint::black_box(view)));
            }
            println!("placed views, one thread alone, {}: {:.0} ns a view", if old { "the lock of before" } else { "fronts and shards" }, began.elapsed().as_nanos() as f64 / VIEWS as f64);
        }
        TEST_OLD.set(false);
    }
}
