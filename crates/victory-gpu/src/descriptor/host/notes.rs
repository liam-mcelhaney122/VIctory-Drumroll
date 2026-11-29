//! What a write of a view heap's slot means for the queue of textures picked
//! by index ([`TextureQueue`]), noted without the queue's lock
//! (on by default, `VICTORY_HEAP_NOTES=0` turns it off; `re_notes/heaplocks.md`).
//!
//! The queue is one mutex per heap. In the form of before every slot write
//! of a texture view took it (the title's threads, through the device's
//! `CopyDescriptorsSimple` and view writes, while they held the slot's stripe
//! lock), every draw that read a queued slot through a table took it, and
//! the heap pass held it while it walked the queue: run `bh-v1` measured 5.3
//! to 9.7 ms a frame of waits there over all threads.
//!
//! Here a write only stores what it means into the slot's word (one atomic
//! compare-exchange, merged with a note not taken yet) and marks the slot in
//! a bitmap. Whoever takes the queue's lock for a pass first applies every
//! marked note ([`Notes::drain`]); nobody else takes that lock.
//!
//! Orderings relied on:
//! - All the operations on one slot's word are one total order (they are
//!   atomic read-modify-writes), as the old form's operations were ordered by
//!   the lock. A note is the composition of everything posted since the last
//!   drain took the word ([`merge`]), so what a drain applies is what the old
//!   form would have left after those operations, but for the write number
//!   (one write applied for several) and `since` of a slot not queued before
//!   (the last write's time, not the first's).
//! - A drain applies its notes in the order of their writes (frame, then
//!   millisecond, then slot), so the write numbers the pass serves newest
//!   first keep the order of the writes to a millisecond.
//! - A writer that has nothing to post for a slot (a write of no texture
//!   view) skips only if the slot has no note waiting *and* is not queued; it
//!   reads the word first and the queue's bit second. A drain sets the
//!   queue's bit before it takes a word that holds a note, so a writer that
//!   saw the word empty after the drain took it sees the bit (all `SeqCst`).
//!   The worst it does is note a removal of a slot the drain has just taken
//!   out (applied as nothing); a removal is never skipped for a queued slot.
//! - Writers of one slot through `mirror` hold its stripe lock, as before;
//!   draws' table reads and stale-making writes of other slots post without
//!   it, which the total order above covers.
//! - Staleness bound: a note whose post (word and mark) finished before a
//!   drain began is applied by that drain; one posted while a drain runs is
//!   applied by it or by the next one.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

use super::{TABLED_GRACE, TextureQueue};

/// There is a note (a word of 0 is none).
const THERE: u64 = 1;
/// The slot leaves the queue first.
const CLEAR: u64 = 1 << 1;
/// Then a texture view's write (`TextureQueue::written`).
const INSERT: u64 = 1 << 2;
/// ... one that leaves the slot as it is if it is queued (`seen`).
const SEEN: u64 = 1 << 3;
/// The clear was a draw's read through a table (counted as such).
const BY_TABLE: u64 = 1 << 4;
/// The write is due [`TABLED_GRACE`] frames after its frame.
const GRACE: u64 = 1 << 5;
const FRAME_SHIFT: u32 = 8;
const FRAME_BITS: u32 = 28;
const MS_SHIFT: u32 = FRAME_SHIFT + FRAME_BITS;
const MS_BITS: u32 = 64 - MS_SHIFT;

/// A slot's note: what drains apply ([`apply`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Note(pub(super) u64);

impl Note {
    /// The slot holds no texture view any more (or a draw read it through a
    /// table, `by_table`): out of the queue.
    pub(super) fn remove(by_table: bool) -> Note {
        Note(THERE | CLEAR | if by_table { BY_TABLE } else { 0 })
    }

    /// A texture view was written in `frame` (`seen`: made from a view the
    /// queue may hold already), due at once or `grace` frames later; `ms`
    /// is when (`crate::host::now_ms`), for a slot not queued before.
    /// (Frames past 2^28 and milliseconds past 2^28, 74 hours, are kept at
    /// the largest.)
    pub(super) fn texture(frame: u64, grace: bool, seen: bool, ms: u64) -> Note {
        let frame = frame.min((1 << FRAME_BITS) - 1);
        let ms = ms.min((1 << MS_BITS) - 1);
        Note(
            THERE
                | INSERT
                | if seen { SEEN } else { 0 }
                | if grace { GRACE } else { 0 }
                | frame << FRAME_SHIFT
                | ms << MS_SHIFT,
        )
    }

    fn frame(self) -> u64 {
        self.0 >> FRAME_SHIFT & ((1 << FRAME_BITS) - 1)
    }

    fn ms(self) -> u64 {
        self.0 >> MS_SHIFT
    }

    fn is_removal(self) -> bool {
        self.0 & INSERT == 0
    }
}

/// What a slot's waiting note `old` (0: none) becomes when `new` follows it.
pub(super) fn merge(old: u64, new: Note) -> u64 {
    if old & THERE == 0 || new.0 & CLEAR != 0 {
        return new.0;
    }
    if new.0 & SEEN == 0 {
        // A write replaces what was inserted, but a slot taken out first
        // still is.
        return new.0 | old & (CLEAR | BY_TABLE);
    }
    // `seen` after an insert does nothing; after a removal (or nothing) it
    // inserts.
    if old & INSERT != 0 { old } else { new.0 | old & (CLEAR | BY_TABLE) }
}

/// Applies `note` to `queue` for slot `index`. Returns whether it took a
/// slot out as read through a table.
pub(super) fn apply(queue: &mut TextureQueue, index: u32, note: Note) -> bool {
    let mut tabled = false;
    if note.0 & CLEAR != 0 && queue.take_out(index) {
        tabled = note.0 & BY_TABLE != 0;
    }
    if note.0 & INSERT != 0 {
        let frame = note.frame();
        let due = if note.0 & GRACE != 0 { frame + TABLED_GRACE } else { 0 };
        queue.written_at(index, frame, due, note.0 & SEEN != 0, note.ms());
    }
    tabled
}

/// How a post went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Posted {
    /// A note now waits where none did.
    New,
    /// Merged into one that waited.
    Merged,
    /// A removal of a slot neither queued nor noted: nothing to do.
    Nothing,
}

/// The notes of one heap's slots.
pub(super) struct Notes {
    words: Box<[AtomicU64]>,
    marks: Box<[AtomicU64]>,
    /// Some mark may be set (a drain with none walks nothing).
    any: AtomicBool,
}

impl Notes {
    pub(super) fn new(count: u32) -> Notes {
        Notes {
            words: (0..count).map(|_| AtomicU64::new(0)).collect(),
            marks: (0..count.div_ceil(64)).map(|_| AtomicU64::new(0)).collect(),
            any: AtomicBool::new(false),
        }
    }

    /// Whether slot `index` has a note waiting.
    pub(super) fn waiting(&self, index: u32) -> bool {
        self.words.get(index as usize).is_some_and(|w| w.load(SeqCst) != 0)
    }

    /// Notes `note` for slot `index`. `queued` says whether the slot may be
    /// in the queue (`Queued::may`); a removal of one that is not, with no
    /// note waiting, is nothing.
    ///
    /// The word is set before the mark: a drain between the two does not
    /// see the note. A writer of the same slot in the form of before (under
    /// the lock, which drains first) could then apply its own operation
    /// before this earlier one, which the next drain applies after it. Only
    /// a process that alternates `VICTORY_HEAP_NOTES` (`VICTORY_AB`) has
    /// such writers beside notes; with the switch fixed, none.
    pub(super) fn post(&self, index: u32, note: Note, queued: impl Fn() -> bool) -> Posted {
        let Some(word) = self.words.get(index as usize) else {
            return Posted::Nothing;
        };
        let mut old = word.load(SeqCst);
        loop {
            // (The word first, the queue's bit second: see the module.)
            if old == 0 && note.is_removal() && !queued() {
                return Posted::Nothing;
            }
            let new = merge(old, note);
            if new == old {
                // (Nothing changes; the mark is set already.)
                return Posted::Merged;
            }
            match word.compare_exchange_weak(old, new, SeqCst, SeqCst) {
                Ok(_) => break,
                Err(now) => old = now,
            }
        }
        let mark = &self.marks[index as usize / 64];
        let bit = 1u64 << (index % 64);
        // (Neighbours are written together: no write of the shared word if
        // the bit is there already.)
        if mark.load(SeqCst) & bit == 0 {
            mark.fetch_or(bit, SeqCst);
        }
        if !self.any.load(SeqCst) {
            self.any.store(true, SeqCst);
        }
        if old == 0 { Posted::New } else { Posted::Merged }
    }

    /// Takes slot `index`'s note, if one waits (under the queue's lock),
    /// leaving the queue's bit set for it (see the module).
    fn take(&self, queue: &TextureQueue, index: u32) -> Option<Note> {
        let word = self.words.get(index as usize)?;
        if word.load(SeqCst) == 0 {
            return None;
        }
        // The queue's bit before the word is taken.
        queue.queued.set(index, true);
        match word.swap(0, SeqCst) {
            0 => None,
            note => Some(Note(note)),
        }
    }

    /// Applies every note marked (under the queue's lock), in the order of
    /// their writes. Returns how many it applied, and of them how many took
    /// a slot out as read through a table.
    pub(super) fn drain(&self, queue: &mut TextureQueue) -> (u64, u64) {
        // (Read first: a take of the queue with nothing noted, as in the
        // form of before, writes no shared word.)
        if !self.any.load(SeqCst) || !self.any.swap(false, SeqCst) {
            return (0, 0);
        }
        let mut taken = Vec::new();
        for (n, mark) in self.marks.iter().enumerate() {
            if mark.load(SeqCst) == 0 {
                continue;
            }
            let mut bits = mark.swap(0, SeqCst);
            while bits != 0 {
                let index = n as u32 * 64 + bits.trailing_zeros();
                bits &= bits - 1;
                if let Some(note) = self.take(queue, index) {
                    taken.push((note.frame(), note.ms(), index, note));
                } else if !queue.contains(index) {
                    queue.queued.set(index, false);
                }
            }
        }
        taken.sort_unstable_by_key(|&(frame, ms, index, _)| (frame, ms, index));
        let mut tabled = 0;
        for &(_, _, index, note) in &taken {
            tabled += u64::from(apply(queue, index, note));
            if !queue.contains(index) {
                queue.queued.set(index, false);
            }
        }
        (taken.len() as u64, tabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the form of before does for one operation, on a model queue:
    /// for comparing a drained note with the operations it stands for.
    fn direct(queue: &mut TextureQueue, index: u32, note: Note) {
        apply(queue, index, note);
    }

    fn state(queue: &TextureQueue, index: u32) -> Option<(u64, u64)> {
        queue.slots.get(&index).map(|w| (w.due, w.written))
    }

    #[test]
    fn a_merged_note_is_what_its_operations_leave() {
        let ops = [
            Note::remove(false),
            Note::remove(true),
            Note::texture(10, false, false, 1),
            Note::texture(11, true, false, 2),
            Note::texture(12, false, true, 3),
            Note::texture(13, true, true, 4),
        ];
        // Every sequence of up to three operations, from a slot queued and
        // from one not.
        for start_queued in [false, true] {
            for a in ops {
                for b in ops {
                    for c in ops {
                        let seq = [a, b, c];
                        let mut model = TextureQueue::default();
                        let mut noted = TextureQueue::default();
                        if start_queued {
                            model.written_at(1, 5, 0, false, 0);
                            noted.written_at(1, 5, 0, false, 0);
                        }
                        let mut word = 0;
                        for op in seq {
                            direct(&mut model, 1, op);
                            word = merge(word, op);
                        }
                        apply(&mut noted, 1, Note(word));
                        assert_eq!(state(&model, 1), state(&noted, 1), "{seq:?} from queued {start_queued}");
                        assert_eq!(model.contains(1), noted.contains(1));
                    }
                }
            }
        }
    }

    #[test]
    fn a_drain_applies_its_notes_in_the_order_of_their_writes() {
        let notes = Notes::new(64);
        let mut queue = TextureQueue::default();
        notes.post(9, Note::texture(5, false, false, 30), || false);
        notes.post(2, Note::texture(5, false, false, 31), || false);
        notes.post(7, Note::texture(4, false, false, 90), || false);
        assert_eq!(notes.drain(&mut queue), (3, 0));
        let by_write: Vec<u32> = {
            let mut v: Vec<(u64, u32)> = queue.slots.iter().map(|(&i, w)| (w.write, i)).collect();
            v.sort_unstable();
            v.into_iter().map(|(_, i)| i).collect()
        };
        assert_eq!(by_write, [7, 9, 2]);
    }

    #[test]
    fn a_removal_of_a_slot_not_queued_is_nothing() {
        let notes = Notes::new(128);
        assert_eq!(notes.post(3, Note::remove(false), || false), Posted::Nothing);
        assert!(!notes.waiting(3));
        assert_eq!(notes.post(3, Note::remove(false), || true), Posted::New);
        assert!(notes.waiting(3));
        let mut queue = TextureQueue::default();
        assert_eq!(notes.drain(&mut queue), (1, 0));
        assert!(!notes.waiting(3));
        assert_eq!(notes.drain(&mut queue), (0, 0));
    }

    #[test]
    fn notes_wait_for_the_drain_and_merge() {
        let notes = Notes::new(256);
        let mut queue = TextureQueue::default();
        assert_eq!(notes.post(200, Note::texture(7, false, false, 0), || false), Posted::New);
        assert_eq!(notes.post(200, Note::texture(8, false, false, 0), || false), Posted::Merged);
        assert!(!queue.contains(200));
        assert_eq!(notes.drain(&mut queue), (1, 0));
        assert_eq!(state(&queue, 200), Some((0, 8)));
        assert!(queue.queued.may(200) || queue.queued.0.is_empty());
        // Read through a table: out, counted.
        assert_eq!(notes.post(200, Note::remove(true), || true), Posted::New);
        assert_eq!(notes.drain(&mut queue), (1, 1));
        assert!(!queue.contains(200));
    }

    /// Several writers, one drain: no slot lost, none seen stale past the
    /// bound. Each writer owns its slots (as the stripe lock makes a slot's
    /// writers one at a time), a remover posts table reads into everyone's
    /// slots, and the drain runs all the while. Each writer then checks that
    /// a drain begun after its last post leaves its slots as its last
    /// operation says; at the end the queue is what each slot's last
    /// operation leaves.
    #[test]
    fn writers_and_one_drain_lose_nothing() {
        use std::sync::{Arc, Barrier, Mutex};
        const WRITERS: u32 = 6;
        const PER: u32 = 300;
        const ROUNDS: u32 = 400;
        let count = WRITERS * PER;
        let queued = Arc::new(super::super::Queued::new(count));
        let queue = Arc::new(Mutex::new(TextureQueue { queued: queued.clone(), ..Default::default() }));
        let notes = Arc::new(Notes::new(count));
        let stop = Arc::new(AtomicBool::new(false));
        let drains = Arc::new(AtomicU64::new(0));
        let start = Arc::new(Barrier::new(WRITERS as usize + 1));
        let drainer = {
            let (queue, notes, stop, drains) = (queue.clone(), notes.clone(), stop.clone(), drains.clone());
            std::thread::spawn(move || {
                while !stop.load(SeqCst) {
                    notes.drain(&mut queue.lock().unwrap());
                    drains.fetch_add(1, SeqCst);
                    std::thread::yield_now();
                }
            })
        };
        // Each slot's last operation as its writer saw it: inserted or not.
        let last: Arc<Vec<AtomicU64>> = Arc::new((0..count).map(|_| AtomicU64::new(0)).collect());
        let writers: Vec<_> = (0..WRITERS)
            .map(|w| {
                let (queue, notes, queued, last, start) = (queue.clone(), notes.clone(), queued.clone(), last.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    let mut x = 0x9e37_79b9u32.wrapping_mul(w + 1);
                    for round in 0..ROUNDS {
                        for k in 0..PER {
                            x ^= x << 13;
                            x ^= x >> 17;
                            x ^= x << 5;
                            let index = w * PER + k;
                            let texture = x % 3 != 0;
                            let note = if texture {
                                Note::texture(u64::from(round), x % 5 == 0, x % 7 == 0, u64::from(round))
                            } else {
                                Note::remove(false)
                            };
                            let q = queued.clone();
                            notes.post(index, note, move || q.may(index));
                            last[index as usize].store(u64::from(texture), SeqCst);
                        }
                        if round % 50 == 49 {
                            // A drain begun now sees everything above.
                            let mut q = queue.lock().unwrap();
                            notes.drain(&mut q);
                            for k in 0..PER {
                                let index = w * PER + k;
                                let want = last[index as usize].load(SeqCst) != 0;
                                assert_eq!(q.contains(index), want, "slot {index} after round {round}");
                            }
                        }
                    }
                })
            })
            .collect();
        start.wait();
        for writer in writers {
            writer.join().unwrap();
        }
        stop.store(true, SeqCst);
        drainer.join().unwrap();
        let mut q = queue.lock().unwrap();
        notes.drain(&mut q);
        for index in 0..count {
            let want = last[index as usize].load(SeqCst) != 0;
            assert_eq!(q.contains(index), want, "slot {index} at the end");
            // The queue's bit says "may": never missing for a queued slot.
            assert!(!want || queued.may(index), "slot {index} queued without its bit");
        }
        assert!(drains.load(SeqCst) > 0);
    }

    /// Table reads posted from other threads into slots being written: the
    /// last operation in the word's order wins, as the lock's order did.
    #[test]
    fn table_reads_from_other_threads_order_with_the_writes() {
        use std::sync::{Arc, Mutex};
        let count = 512;
        let queued = Arc::new(super::super::Queued::new(count));
        let queue = Arc::new(Mutex::new(TextureQueue { queued: queued.clone(), ..Default::default() }));
        let notes = Arc::new(Notes::new(count));
        let readers: Vec<_> = (0..3)
            .map(|r| {
                let (notes, queued) = (notes.clone(), queued.clone());
                std::thread::spawn(move || {
                    for round in 0..200u32 {
                        for index in (r..count).step_by(3) {
                            let q = queued.clone();
                            notes.post(index, if round % 2 == 0 { Note::remove(true) } else { Note::texture(1, false, false, 0) }, move || q.may(index));
                        }
                    }
                })
            })
            .collect();
        for _ in 0..200 {
            notes.drain(&mut queue.lock().unwrap());
        }
        for reader in readers {
            reader.join().unwrap();
        }
        let mut q = queue.lock().unwrap();
        notes.drain(&mut q);
        // Each reader's last round (199) inserted its slots.
        for index in 0..count {
            assert!(q.contains(index), "slot {index}");
        }
    }
}
