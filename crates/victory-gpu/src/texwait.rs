//! What the queue of textures picked by index waits for, a line a second
//! (`VICTORY_TEXWAIT=1`; off: nothing is counted but a few stops of the
//! pass). The frame line's "textures waiting" is the whole queue
//! (`TextureQueue::census`'s first count): slots never looked at, slots
//! whose memory was not mapped at the last look, slots uploaded with part of
//! their memory, slots uploaded whole that wait only for a look again, and
//! table slots in their grace. This line tells them apart, says how long the
//! oldest of those not yet shown whole has waited, how many slots show the
//! neutral texture or an older level while their upload runs, what the pass
//! uploaded and why it stopped.
//!
//! And the one change of its own: `VICTORY_FLIP_AT_LANDING=1` (A/B-able)
//! makes the slots whose upload has run as soon as the landing thread has
//! seen its submission finish (on a thread of their own, [`kick_flips`]),
//! rather than at the next texture pass.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the line is written (read once).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TEXWAIT").is_some_and(|v| v == "1"))
}

/// Whether slots whose upload has run are made at the landing
/// (`VICTORY_FLIP_AT_LANDING=1`; off: at the next texture pass, as before).
/// May be named in `VICTORY_AB`.
pub(crate) fn flip_at_landing() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_FLIP_AT_LANDING") {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FLIP_AT_LANDING").is_some_and(|v| v == "1"))
}

/// Wakes the thread that makes the slots whose upload has run
/// ([`crate::descriptor::host::flip_at_landing`]), made at the first call.
/// Not on the landing thread itself: making a slot may make a host copy and
/// take a slot's stripe lock, which a title thread may hold while it waits
/// for a landing. A wake while it is at work is kept for its next turn
/// (`park`'s token), so none is lost; one it cannot serve (the heap busy) is
/// left to the next texture pass. Holds one thread (2 MiB of stack reserved,
/// committed as used).
pub(crate) fn kick_flips() {
    static FLIPPER: std::sync::OnceLock<Option<std::thread::Thread>> = std::sync::OnceLock::new();
    let flipper = FLIPPER.get_or_init(|| {
        std::thread::Builder::new()
            .name("victory-flips".into())
            .spawn(|| {
                loop {
                    std::thread::park();
                    crate::descriptor::host::flip_at_landing();
                }
            })
            .ok()
            .map(|h| h.thread().clone())
    });
    if let Some(flipper) = flipper {
        flipper.unpark();
    }
}

/// The looks again at a texture picked by index after its whole upload
/// (`draw.rs` `RECHECK_FRAMES`: 4, 12, 40, 120, 400 frames on), made lean
/// (`VICTORY_RECHECK_LEAN=1`; off; may be named in `VICTORY_AB`): a slot
/// whose memory the title shows at no other address ends its looks after
/// the first [`LEAN_LOOKS`] found it as it was; a slot whose memory is shown
/// elsewhere too keeps every look. What the looks are for: a texture whose
/// bytes change with no view written, no mapping told and no write behind
/// the guards (a staging buffer made for one upload is not watched,
/// `texture.rs` `once`). Of the changes the looks found in the runs read
/// (the first 200 logged of each), 371 of 381 were of memory shown at other
/// addresses; of the rest, two were found at the fourth look (120 frames),
/// which the lean form misses: it misses any change of a texture on memory
/// of its own made after its second look and told of by nothing.
///
/// With it on, one slot in [`lean_sample`] keeps every look all the same,
/// and a change such a look finds past the lean end is counted as one the
/// lean form missed ([`lean_line`]); with it off, the same changes are
/// counted, of every slot.
pub(crate) fn recheck_lean() -> bool {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_RECHECK_LEAN") {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_RECHECK_LEAN").is_some_and(|v| v == "1"))
}

/// Looks a slot on memory of its own gets with [`recheck_lean`] (4 and 12
/// frames after its upload).
pub(crate) const LEAN_LOOKS: u8 = 2;

/// One slot in this many keeps every look with [`recheck_lean`] on, for its
/// check (`VICTORY_RECHECK_LEAN_SAMPLE`; 16; 0: none).
pub(crate) fn lean_sample() -> u32 {
    static N: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_RECHECK_LEAN_SAMPLE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16)
    })
}

/// What happens after a look at slot `index` (its `looks_done`-th, counted
/// from 1) found it as it was, on memory shown elsewhere too or not
/// (`own`): whether its looks end here, with the lean form `lean` and one
/// slot in `sample` kept whole.
pub(crate) fn lean_ends(lean: bool, index: u32, looks_done: u8, own: bool, sample: u32) -> bool {
    lean && own && looks_done >= LEAN_LOOKS && !(sample != 0 && index.is_multiple_of(sample))
}

/// Whether a change found by a slot's `looks_done`-th look, on memory of its
/// own or not, is one the lean form would have missed.
pub(crate) fn lean_would_miss(looks_done: u8, own: bool) -> bool {
    own && looks_done > LEAN_LOOKS
}

/// Since the last [`lean_line`]: looks made, looks found changed, slots
/// whose looks the lean form ended, changes it would have missed found with
/// it on (sampled slots) and with it off (all slots).
static LEAN: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
pub(crate) const LEAN_LOOKED: usize = 0;
pub(crate) const LEAN_CHANGED: usize = 1;
pub(crate) const LEAN_ENDED: usize = 2;
pub(crate) const LEAN_MISSED_ON: usize = 3;
pub(crate) const LEAN_MISSED_OFF: usize = 4;

pub(crate) fn lean_count(at: usize) {
    LEAN[at].fetch_add(1, Relaxed);
}

/// The lean form's counts since the last call, as a line.
pub(crate) fn lean_line() {
    let [looked, changed, ended, missed_on, missed_off] = LEAN.each_ref().map(|c| c.swap(0, Relaxed));
    tracing::info!(
        "looks at textures after their whole upload, a second: {looked} made, {changed} found changed; VICTORY_RECHECK_LEAN {}: \
         {ended} slots on memory of their own ended their looks after {LEAN_LOOKS}; changes past that found on such memory \
         (the lean form misses them): {missed_on} in sampled slots with it on, {missed_off} with it off",
        if recheck_lean() { "on" } else { "off" }
    );
}

/// What a slot of the queue is, by what is known of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Never looked at: written (or its memory changed) and not taken yet.
    New = 0,
    /// Looked at, its memory not mapped then; never uploaded since.
    Away = 1,
    /// Uploaded with part of its memory; looked at again for more.
    Partly = 2,
    /// Uploaded whole; waits only for a look that it is still as it was.
    Recheck = 3,
}

const KINDS: usize = 4;

/// The kind of a slot of the queue from its entry: `looks` in a row that
/// found nothing to upload (1 after a whole upload), `mapped` bytes at the
/// last upload in part (0: none), and whether it holds a fingerprint of a
/// whole upload.
pub(crate) fn kind(looks: u8, mapped: u64, checked: bool) -> Kind {
    if checked {
        Kind::Recheck
    } else if mapped > 0 {
        Kind::Partly
    } else if looks > 0 {
        Kind::Away
    } else {
        Kind::New
    }
}

/// The queue at one moment: slots by kind, due now or later; of the not due
/// new ones, those held back for room; and the milliseconds the oldest slot
/// not shown whole (new, away or in part) has waited, due and not due.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reasons {
    pub(crate) due: [u64; KINDS],
    pub(crate) later: [u64; KINDS],
    pub(crate) held: u64,
    pub(crate) oldest_due_ms: u64,
    pub(crate) oldest_later_ms: u64,
}

impl Reasons {
    /// One slot: its kind, whether due, whether held, and when it began to
    /// wait (`crate::host::now_ms`; 0: not known) against `now`.
    pub(crate) fn add(&mut self, kind: Kind, due: bool, held: bool, since: u64, now: u64) {
        let k = kind as usize;
        if due {
            self.due[k] += 1;
        } else {
            self.later[k] += 1;
            self.held += u64::from(held);
        }
        if kind != Kind::Recheck && since != 0 {
            let waited = now.saturating_sub(since);
            let oldest = if due { &mut self.oldest_due_ms } else { &mut self.oldest_later_ms };
            *oldest = (*oldest).max(waited);
        }
    }

    pub(crate) fn total(&self) -> u64 {
        self.due.iter().chain(&self.later).sum()
    }
}

/// Counts since the last line (taken by it), when [`on`]:
/// 0 uploads whole, 1 uploads in part, 2 their bytes;
/// 3 uploads of slots that waited for memory and were made due by the
/// runtime's word of the mapping, 4 those found by a timed look;
/// 5 passes, 6 passes that stopped at the frame's bytes, 7 at the pass's
/// time, 8 at the commit guard or a staging buffer refused, 9 slots refused
/// for the card's room;
/// 10 slots made after their upload at a texture pass, 11 their ms from the
/// asking, 12 the same at the landing, 13 their ms, 14 by the uploads
/// ahead's thread, 15 their ms.
static COUNTS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];

pub(crate) const UP_WHOLE: usize = 0;
pub(crate) const UP_PARTLY: usize = 1;
pub(crate) const UP_BYTES: usize = 2;
pub(crate) const UP_TOLD: usize = 3;
pub(crate) const UP_LOOKED: usize = 4;
pub(crate) const PASSES: usize = 5;
pub(crate) const STOP_BYTES: usize = 6;
pub(crate) const STOP_TIME: usize = 7;
pub(crate) const STOP_GUARD: usize = 8;
pub(crate) const REFUSED_ROOM: usize = 9;

/// Where slots whose upload has run are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlipSite {
    Pass = 0,
    Landing = 1,
    Ahead = 2,
}

pub(crate) fn count(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Relaxed);
}

/// A slot made after its upload at `site`, `ms` after it was asked for.
pub(crate) fn flipped(site: FlipSite, ms: u64) {
    if on() {
        COUNTS[10 + 2 * site as usize].fetch_add(1, Relaxed);
        COUNTS[11 + 2 * site as usize].fetch_add(ms, Relaxed);
    }
}

/// Slots waiting to be made after their upload, at one moment: of a texture
/// new to the slot (it shows the neutral texture, or what it showed before
/// when that was a kin of it) and of a sharper level of the texture it shows
/// (an older level meanwhile); of all of them, those whose submission has
/// finished already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flips {
    pub(crate) neutral: u64,
    pub(crate) older: u64,
    pub(crate) ready: u64,
}

/// When the last line was written (`crate::host::now_ms`, +1).
static LAST: AtomicU64 = AtomicU64::new(0);

/// Whether a line is due at `now` (once a second); takes the turn.
pub(crate) fn due(now: u64) -> bool {
    let last = LAST.load(Relaxed);
    on() && now + 1 >= last + 1000 && LAST.compare_exchange(last, now + 1, Relaxed, Relaxed).is_ok()
}

/// The line, from the queue now (`reasons`), the slots waiting to be made
/// (`flips`) and the counts since the last line.
pub(crate) fn line(reasons: &Reasons, flips: &Flips) {
    let c = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    let mean = |n: u64, ms: u64| if n == 0 { 0.0 } else { ms as f64 / n as f64 };
    #[cfg(feature = "diagnostics")]
    let phase = crate::ab::now().1;
    #[cfg(not(feature = "diagnostics"))]
    let phase = u32::MAX;
    let [dn, da, dp, dr] = reasons.due;
    let [ln, la, lp, lr] = reasons.later;
    tracing::info!(
        "texture queue a second (VICTORY_TEXWAIT=1): {} slots; due now: {dn} never looked at, {da} memory away at the last look, \
         {dp} uploaded in part, {dr} uploaded whole for a look again; not due: {ln} never looked at ({} held for room, the rest a \
         table's grace or due next frame), {la} memory away, {lp} in part, {lr} uploaded whole for a look again; the oldest not shown \
         whole has waited {} ms due, {} ms not due; slots shown late: {} new to the slot, {} a sharper level, {} of them with their upload run; \
         uploads {} whole {} in part {} MB, of slots that waited for memory {} told by the mapping {} found by a look; {} passes, stopped \
         at the bytes {}, the time {}, the commit guard or staging {}; {} refused for room; made after the upload: {} at a pass ({:.0} ms \
         from the asking), {} at the landing ({:.0} ms), {} by the uploads ahead ({:.0} ms); VICTORY_FLIP_AT_LANDING {}; A/B phase {}",
        reasons.total(),
        reasons.held,
        reasons.oldest_due_ms,
        reasons.oldest_later_ms,
        flips.neutral,
        flips.older,
        flips.ready,
        c[UP_WHOLE],
        c[UP_PARTLY],
        c[UP_BYTES] >> 20,
        c[UP_TOLD],
        c[UP_LOOKED],
        c[PASSES],
        c[STOP_BYTES],
        c[STOP_TIME],
        c[STOP_GUARD],
        c[REFUSED_ROOM],
        c[10],
        mean(c[10], c[11]),
        c[12],
        mean(c[12], c[13]),
        c[14],
        mean(c[14], c[15]),
        if flip_at_landing() { "on" } else { "off" },
        if phase == u32::MAX { "none".to_string() } else { phase.to_string() },
    );
    lean_line();
}

/// What the frame line's "waiting" of textures picked by index is, in words
/// after it (the word itself stays, for the scripts that read it): the
/// queue's `queued` slots, of which `due`, `away` (memory not mapped at the
/// last look), `partly` (uploaded in part), `rechecks` (uploaded whole and
/// shown, waiting for a look), and the rest: written slots not due yet,
/// most of them a table's slots in their grace, which the draw that reads
/// them uploads.
pub(crate) fn queue_words(queued: u64, due: u64, away: u64, partly: u64, rechecks: u64) -> String {
    let rest = queued.saturating_sub(due + away + partly + rechecks);
    format!(
        "the waiting are the queue's slots, not textures missing: {due} due, {away} memory away, {partly} uploaded in part, \
         {rechecks} uploaded and shown awaiting a look, {rest} written and not due yet (tables' slots in their grace)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lean_form_ends_only_own_memory_after_its_looks() {
        // Off: never.
        assert!(!lean_ends(false, 1, 5, true, 16));
        // Memory shown elsewhere: never.
        assert!(!lean_ends(true, 1, 5, false, 16));
        // Own memory: after the second look, not the first.
        assert!(!lean_ends(true, 1, 1, true, 16));
        assert!(lean_ends(true, 1, 2, true, 16));
        // A sampled slot keeps every look; with no sample, none does.
        assert!(!lean_ends(true, 32, 2, true, 16));
        assert!(lean_ends(true, 32, 2, true, 0));
        // What it would miss: a change on own memory at the third look on.
        assert!(!lean_would_miss(2, true));
        assert!(lean_would_miss(3, true));
        assert!(!lean_would_miss(5, false));
    }

    #[test]
    fn the_queue_words_add_up() {
        let words = queue_words(100, 10, 20, 5, 40);
        assert!(words.contains("10 due, 20 memory away, 5 uploaded in part, 40 uploaded and shown"), "{words}");
        assert!(words.contains("25 written and not due yet"), "{words}");
        // A count read at another moment than the others never goes below 0.
        assert!(queue_words(3, 2, 2, 0, 0).contains("0 written"));
    }

    #[test]
    fn kinds_follow_the_entry() {
        assert_eq!(kind(0, 0, false), Kind::New);
        assert_eq!(kind(3, 0, false), Kind::Away);
        assert_eq!(kind(0, 4096, false), Kind::Partly);
        // A whole upload sets one look and a fingerprint: not "away".
        assert_eq!(kind(1, 0, true), Kind::Recheck);
        assert_eq!(kind(2, 4096, true), Kind::Recheck);
    }

    #[test]
    fn reasons_count_and_age_only_what_is_not_shown_whole() {
        let mut r = Reasons::default();
        r.add(Kind::New, true, false, 900, 1000);
        r.add(Kind::Away, false, false, 100, 1000);
        r.add(Kind::New, false, true, 990, 1000);
        // An uploaded slot's wait does not count, however old.
        r.add(Kind::Recheck, false, false, 1, 1000);
        // Nor one with no start.
        r.add(Kind::Partly, true, false, 0, 1000);
        assert_eq!(r.due, [1, 0, 1, 0]);
        assert_eq!(r.later, [1, 1, 0, 1]);
        assert_eq!(r.held, 1);
        assert_eq!(r.total(), 5);
        assert_eq!(r.oldest_due_ms, 100);
        assert_eq!(r.oldest_later_ms, 900);
    }

    #[test]
    fn a_held_slot_that_is_due_is_counted_due_only() {
        let mut r = Reasons::default();
        r.add(Kind::New, true, true, 0, 5);
        assert_eq!((r.due[0], r.held), (1, 0));
    }
}
