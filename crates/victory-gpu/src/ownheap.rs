//! The buffers of the title's write-combined general heap in card memory the processor maps
//! (`VICTORY_OWN_HEAP=1`, off by default; nothing changes when it is off). The reading behind
//! it and the routes weighed: `re_notes/ownheap.md`.
//!
//! **What the heap is** (build 1.0.2.1, read; image offsets). `title+0x1e1cf60` makes nine
//! memory pools once at start. The third, "Game Physical", is one write-combined graphics
//! allocation: 0x4fd00000 bytes on the console model the series-s runs use, 0x89700000 on the
//! other (the size table at `title+0x6186258`). Two kinds of things take their memory there
//! through one routine (`title+0x2474690`): the title's buffer objects (`title+0x6dc20`, the
//! call at `title+0x6dce2`) and its textures (`title+0x193de10`: render targets, depth
//! buffers, and textures the title's processor fills).
//!
//! **Why not the whole heap.** A texture of the title's is brought to the card by the layer's
//! processor: it reads the texture's bytes in title memory when the write watch says they
//! changed, and turns them into the host's layout. In run `20261128-194920-combined3` those
//! reads were about two fifths of all pages of the heap the layer's own copies touched first
//! (20,640 of 52,364 over 20 frames, by caller: `texture::refresh_timed`). With the whole heap
//! in card memory every one of them would go through the bus (13 to 42 MB/s here), and the
//! write watch that says when to read would be gone (the mapping cannot be watched), which
//! leaves a hash of the whole texture at every check. So the heap stays ordinary memory, the
//! textures stay as they are, and **the buffers leave it one by one**.
//!
//! **How a buffer leaves.** `crate::cardua` already does it for unordered-access buffers the
//! title never reads: the title's allocation of a buffer object's memory (`title+0x6dce2`)
//! asks the layer, which gives memory of a pool of its own in card memory the processor maps,
//! and the title's free of it (`title+0x1086b0`) gives it back once the submissions sent
//! before have run. This switch widens that pool to **every buffer without unordered access**
//! (`crate::cardua::decide_written`): only the title's processor writes such a buffer, so in
//! the pool the card reads what the title wrote with nothing in between. No host copy, no
//! refresh, no write watch, no guard, no landing and no flight exists for it.
//!
//! **What this module adds: the layer's own steps in the queue's order.** A buffer in the pool
//! has no title memory apart from the card's. A step of ours that read it on the processor at
//! a submission would read through the bus, and one that wrote it there would be seen by
//! lists still in the air. So with the switch:
//!
//! - a constant fill out of the pool is a copy on the card in a list of ours ahead of the
//!   submission's lists ([`fill`], [`take_batch`]);
//! - a title copy into the pool is done on the card at its place in its list, and title
//!   memory is not written at the submission (`crate::host::place`, [`copied_into`]). A fill
//!   of the same submission that reads what such a copy writes takes the copy's source
//!   instead ([`plan`]): the bytes the processor took for it, or the place on the card it
//!   copies from;
//! - a title copy out of the pool is done on the card at its place, and its destination
//!   lands like any shader's write ([`copied_out`]);
//! - another host copy over the pool's memory (a view's own bytes) takes them from the pool
//!   on the card ([`from_heap`], [`coming`]);
//! - a view of placed memory in the pool is named whole in its record
//!   (`crate::descriptor`, [`moved`]): the pool lies past 1 TiB.
//!
//! **What still reads the pool on the processor is counted** ([`read_begin`],
//! [`texture_read`], [`step_copy`], [`landing`]) and said on the frame-rate line ([`log`]):
//! each is slow, and at a submission may be early. They are to be 0.
//!
//! **Fall-backs: a buffer is allocated by the title as before** when the switch is off; the
//! buffer has unordered access (that is `VICTORY_CARD_UA`'s rule), is too big or was not told;
//! the pool is full; the card's steps or the copies at their place are off (fills and copies
//! could not keep the queue's order); the card offers no memory the processor maps; the
//! card's budget is too small ([`fits`]); or the host refuses the pool. The run goes on.
//!
//! **What it leans on, not shown without a run.**
//! - The title does not rewrite a buffer the card has yet to read: on the console the card
//!   reads the title's memory itself, so the title must already wait for its own fences
//!   before it writes over or frees such memory. That holds here as long as the layer tells
//!   the title of a submission only after the host has run it.
//! - What the processor stores through the write-combined mapping is in card memory when the
//!   card runs the list that reads it, as for every upload.
//! - The title's own reads of its buffers through the bus are few (the census of run
//!   combined3 had one page a frame read first outside landed ranges, by `title+0xb96b8f`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use crate::shadow::Shadow;

#[path = "ownheap/check.rs"]
mod check;
#[path = "ownheap/named.rs"]
mod named;

const MIB: u64 = 1 << 20;

/// Whether the switch is set (`VICTORY_OWN_HEAP`, read once).
pub fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_OWN_HEAP"))
}

/// What everything else of the run needs of the card's memory at its peak
/// (`VICTORY_OWN_HEAP_REST_MB`, 8400). The default is run `20261128-194920-combined3`'s peak
/// of 7,911 MB in use (measured, its `summary.txt`) plus 440 MB for the top texture level
/// (an earlier agent's figure, not verified), rounded up. Host copies of the heap's buffers
/// that lie in card memory today are in that figure and go away with the switch, so it
/// errs towards refusing.
fn rest() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| std::env::var("VICTORY_OWN_HEAP_REST_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(8400) * MIB)
}

/// Whether the card's budget holds a pool of `pool` bytes beside everything else: what is in
/// use now or `rest` (what the rest of the run needs at its peak), whichever is more, plus
/// the pool.
pub(crate) fn fits(budget: u64, in_use: u64, pool: u64, rest: u64) -> bool {
    in_use.max(rest).checked_add(pool).is_some_and(|need| need <= budget)
}

/// For `crate::cardua`, when it makes its pool: `bytes` if the switch is set and everything
/// the wider pool leans on is there; `None` leaves the pool as that module's own switch
/// says (said once, with the reason, if this switch was set).
pub(crate) fn pool_size(bytes: u64) -> Option<u64> {
    if !wanted() {
        return None;
    }
    let why = (|| -> Result<(u64, u64), String> {
        // Fills and copies keep the queue's order only through these two.
        if !crate::host::card_steps_on() {
            return Err("the card's steps are off (VICTORY_CARD_STEPS): a constant fill has no destination the card can write".into());
        }
        if !crate::host::copies_at_their_place() {
            return Err("copies at their place are off (VICTORY_COPIES_IN_PLACE=0): title copies would write the pool at the submission".into());
        }
        let host = crate::host::host().ok_or("no host device")?;
        if !host.mapped_card_memory() {
            return Err("the card offers no memory the processor maps (D3D12_HEAP_TYPE_GPU_UPLOAD)".into());
        }
        let [budget, in_use, ..] = host.video_memory().ok_or("the card's memory budget cannot be asked")?;
        if !fits(budget, in_use, bytes, rest()) {
            return Err(format!(
                "the card's budget is too small: {} MB, with {} MB in use now, {} MB kept for the rest of the run (VICTORY_OWN_HEAP_REST_MB) and {} MB for the pool (VICTORY_OWN_HEAP_MB)",
                budget / MIB,
                in_use / MIB,
                rest() / MIB,
                bytes / MIB
            ));
        }
        Ok((budget, in_use))
    })();
    match why {
        Ok((budget, in_use)) => {
            tracing::warn!(
                pool_mb = bytes / MIB,
                biggest_buffer_kb = crate::cardua::heap_most() >> 10,
                card_memory_in_use_mb = in_use / MIB,
                budget_mb = budget / MIB,
                "own heap (VICTORY_OWN_HEAP): buffers of the title's that only its processor writes are made in a pool in card memory the processor maps, not in the title's write-combined heap: no host copy, refresh, write watch or landing for them; fills and title copies that touch them are done on the card in the queue's order"
            );
            Some(bytes)
        }
        Err(why) => {
            tracing::warn!(why, "own heap (VICTORY_OWN_HEAP): not working; every buffer without unordered access is allocated by the title as before");
            None
        }
    }
}

/// Whether `[address, address + len)` lies wholly in the pool, with the switch.
#[inline]
pub(crate) fn holds(address: u64, len: u64) -> bool {
    wanted() && crate::cardua::inside(address, len)
}

/// The check of the live read (`VICTORY_OWN_HEAP_CHECK`, [`check`]): the submitting thread
/// begins to prepare submission `number`.
#[inline]
pub(crate) fn preparing(number: u64) {
    check::preparing(number);
}

/// The check: the card has run submission `number`; no fence behind it is told yet.
#[inline]
pub(crate) fn ran(number: u64) {
    check::ran(number);
}

/// The check: `list` reads `[address, address + len)` of the pool in place.
#[inline]
pub(crate) fn read_by(list: &crate::host::HostList, address: u64, len: u64) {
    if check::on() {
        check::read_by(list.key(), address, len);
    }
}

/// [`read_by`] for the list with this key.
#[inline]
pub(crate) fn read_by_key(key: usize, address: u64, len: u64) {
    if check::on() {
        check::read_by(key, address, len);
    }
}

/// The check: these lists are submitted now.
#[inline]
pub(crate) fn submitting(runs: &[&crate::host::HostList]) {
    if check::on() {
        check::submitting(runs.iter().map(|l| l.key()));
    }
}

/// The check: a buffer of the pool is made; the title frees one; it locks one to write it
/// (`kind`: its lock record's, 2 the rotating lock).
#[inline]
pub(crate) fn made(at: u64, len: u64) {
    check::made(at, len);
}

#[inline]
pub(crate) fn freed(at: u64) {
    check::freed(at);
}

#[inline]
pub(crate) fn locked(at: u64, len: u64, kind: u8) {
    check::locked(at, len, kind);
}

/// Whether `[address, address + len)` meets the pool, with the switch.
#[inline]
fn touches(address: u64, len: u64) -> bool {
    if !wanted() {
        return false;
    }
    let (lo, hi) = crate::cardua::span();
    hi != 0 && address < hi && address.saturating_add(len.max(1)) > lo
}

/// For `crate::descriptor`: the pool's span with the switch (zeros: none), whose placed
/// views are named whole in their records.
#[inline]
pub(crate) fn moved() -> (u64, u64) {
    if wanted() { crate::cardua::span() } else { (0, 0) }
}

/// Whether the copy numbered `id` is the pool's, with the switch.
#[inline]
pub(crate) fn is_heap(id: u64) -> bool {
    wanted() && crate::cardua::is_pool(id)
}

/// What a title copy into the pool copies from.
#[derive(Debug)]
pub(crate) enum Source {
    /// The bytes the processor took for it at the submission (the list's upload memory
    /// holds the same).
    Bytes(Vec<u8>),
    /// Title memory at this address, which the card copies out of a host copy.
    Card(usize),
}

/// A title copy of this submission whose destination lies in the pool: done on the card at
/// its place in its list.
#[derive(Debug)]
pub(crate) struct Write {
    dst: usize,
    len: usize,
    source: Source,
}

/// What the writes of a submission so far say of `[at, at + len)`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Written {
    /// None of them writes any of it.
    Nothing,
    /// The last one that writes any of it writes all of it: its number, and the offset of
    /// `at` in it.
    Whole(usize, usize),
    /// The last one that writes any of it writes only part of it.
    Part,
}

/// Which of `writes` (in the order of the submission's steps) a read of `[at, at + len)`
/// behind them all sees. Pure.
pub(crate) fn written_by(writes: &[Write], at: usize, len: usize) -> Written {
    let end = at.saturating_add(len.max(1));
    for (i, w) in writes.iter().enumerate().rev() {
        let w_end = w.dst.saturating_add(w.len);
        if w.dst < end && at < w_end {
            return if w.dst <= at && end <= w_end { Written::Whole(i, at - w.dst) } else { Written::Part };
        }
    }
    Written::Nothing
}

/// Where a fill of `[src, src + len)` out of the pool takes its bytes, behind `writes`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan<'a> {
    /// These bytes: what the processor took for the copy that writes them.
    Bytes(&'a [u8]),
    /// Title memory at this address as the card holds it ahead of the submission's lists:
    /// `src` itself if no copy of the submission writes it, else the source of the copy that
    /// does (through copies that wrote that, and so on).
    Card(usize),
    /// Title memory at `src` as the card holds it ahead of the submission's lists, although
    /// a copy of the submission writes it first: the fill gets the bytes from before. Why.
    Early(&'static str),
}

/// [`Plan`] of a fill. Pure.
///
/// Why a copy's source is what the fill reads: the card does the copy at its place in its
/// list and the fill's bytes are wanted as of the submission's steps, in their order; the
/// copy's source, as it was when the copy's step came, is what the copy puts. That is the
/// source as the card holds it ahead of the lists unless an earlier copy of the submission
/// wrote it, which is followed in turn; a shader of the same submission that writes it in
/// between is not seen (nor was it before: the processor read title memory at the
/// submission).
pub(crate) fn plan(writes: &[Write], src: usize, len: usize) -> Plan<'_> {
    let (mut at, mut upto) = (src, writes.len());
    // (As deep as copies of one submission feed one another; more is said, not followed.)
    for _ in 0..8 {
        match written_by(&writes[..upto], at, len) {
            Written::Nothing => return Plan::Card(at),
            Written::Part => return Plan::Early("a copy of the same submission writes part of it"),
            Written::Whole(i, delta) => match &writes[i].source {
                Source::Bytes(bytes) => {
                    return match bytes.get(delta..delta + len) {
                        Some(bytes) => Plan::Bytes(bytes),
                        None => Plan::Early("the bytes taken for its copy are fewer than the copy"),
                    };
                }
                Source::Card(from) => {
                    at = from + delta;
                    upto = i;
                }
            },
        }
    }
    Plan::Early("copies of the same submission feed one another more than eight deep")
}

/// Per frame-rate line, fills out of the pool. In order: copied on the card from the pool
/// and their bytes; taken from the bytes the processor took for a copy of the same
/// submission; copied on the card from such a copy's source; **early** (the fill reads the
/// pool ahead of a copy of the same submission that writes its bytes); left to the
/// processor (no destination the card can write: through the bus, and maybe early) and
/// their bytes.
static FILLS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// One copy for the card to do ahead of a submission's lists.
struct Entry {
    to: ID3D12Resource,
    at: u64,
    from: ID3D12Resource,
    off: u64,
    n: u64,
}

struct Flying {
    fence: u64,
    list: (ID3D12CommandAllocator, ID3D12GraphicsCommandList),
    _kept: Vec<ID3D12Resource>,
}

#[derive(Default)]
struct Lists {
    pending: Vec<Entry>,
    free: Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList)>,
    flying: VecDeque<Flying>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Lists {}

static LISTS: Mutex<Option<Lists>> = Mutex::new(None);

fn push(entry: Entry) {
    LISTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Lists::default).pending.push(entry);
}

/// Where the card finds title memory `[at, at + len)` that a copy in place holds: the pool,
/// or the owned buffer (`crate::ownbuf`). `None`: neither.
fn in_place(at: u64, len: u64) -> Option<(ID3D12Resource, u64)> {
    crate::cardua::place(at, len).or_else(|| crate::ownbuf::card_place(at, len))
}

/// A constant fill of `len` bytes out of title memory at `src`, at a submission: `data` is
/// where the processor would put them, `to` (buffer, offset) the same place as the card
/// writes it, `writes` the title copies into the pool of this submission so far. True if
/// the fill is done here (on the card ahead of the submission's lists, or from bytes the
/// processor holds); false leaves it to the caller (not the pool's memory, or no
/// destination the card can write).
pub(crate) fn fill(data: usize, src: usize, len: usize, to: Option<(&ID3D12Resource, u64)>, writes: &[Write]) -> bool {
    if len == 0 || !holds(src as u64, len as u64) {
        return false;
    }
    let planned = plan(writes, src, len);
    // The bytes the processor took for the copy that writes them: no card step at all.
    if let Plan::Bytes(bytes) = planned {
        // SAFETY: the caller's destination of `len` bytes in memory the processor writes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data as *mut u8, len) };
        FILLS[2].fetch_add(1, Relaxed);
        return true;
    }
    let Some((buffer, at)) = to else {
        FILLS[5].fetch_add(1, Relaxed);
        FILLS[6].fetch_add(len as u64, Relaxed);
        return false;
    };
    let ahead = |why: Option<&'static str>| {
        if let Some(why) = why {
            early(src, len, why);
        }
        crate::cardua::place(src as u64, len as u64)
    };
    let mut live = false;
    let from = match planned {
        Plan::Card(from) if from == src => {
            FILLS[0].fetch_add(1, Relaxed);
            FILLS[1].fetch_add(len as u64, Relaxed);
            check::read_now(src as u64, len as u64);
            live = true;
            ahead(None)
        }
        // The copy's source on the card, where a copy in place holds it.
        Plan::Card(from) => match in_place(from as u64, len as u64) {
            Some(place) => {
                FILLS[3].fetch_add(1, Relaxed);
                if holds(from as u64, len as u64) {
                    check::read_now(from as u64, len as u64);
                }
                Some(place)
            }
            None => {
                check::read_now(src as u64, len as u64);
                ahead(Some("its copy's source is not in a copy in place"))
            }
        },
        Plan::Early(why) => {
            check::read_now(src as u64, len as u64);
            ahead(Some(why))
        }
        Plan::Bytes(_) => None,
    };
    let Some((from, off)) = from else {
        return false;
    };
    if live {
        // (The check: the card reads these bytes when it runs the batch; one in so many
        // is taken now, as the submitting thread read them before the pool.)
        check::fill_noted(src as u64, len, data, buffer);
    }
    push(Entry { to: buffer.clone(), at, from, off, n: len as u64 });
    true
}

/// A fill reads the pool ahead of a copy of its own submission that writes its bytes:
/// counted, and the first few said.
fn early(src: usize, len: usize, why: &'static str) {
    if FILLS[4].fetch_add(1, Relaxed) < 16 {
        tracing::warn!(
            src = format_args!("{src:#x}"),
            len,
            why,
            "own heap: a constant fill reads the pool AHEAD of a title copy of the same submission that writes its bytes (it gets the bytes from before that copy)"
        );
    }
}

/// Per frame-rate line, title copies. In order: into the pool at their place and their
/// bytes; out of the pool at their place and their bytes; of those, the ones whose source
/// the processor read all the same (a step of the submission reads the destination on the
/// processor) and their bytes; done by the processor at a submission with the source in
/// the pool and their bytes; the same with the destination in the pool and their bytes.
static COPIES: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

/// A title copy at its place whose destination `[dst, dst + len)` lies in the pool is
/// prepared at a submission: `bytes` are what the processor took for it (`None`: the card
/// copies it out of a host copy of `src`). Noted for the fills behind it.
pub(crate) fn copied_into(writes: &mut Vec<Write>, dst: usize, src: usize, len: usize, bytes: Option<Vec<u8>>) {
    COPIES[0].fetch_add(1, Relaxed);
    COPIES[1].fetch_add(len as u64, Relaxed);
    check::copied_into(dst as u64, len as u64);
    writes.push(Write { dst, len, source: bytes.map_or(Source::Card(src), Source::Bytes) });
}

/// A title copy at its place takes `[src, src + len)` on the card; `lands`: its
/// destination's title memory is left to the landing (else the processor reads the source
/// at the submission after all). True, and counted, if the source lies in the pool.
pub(crate) fn copied_out(src: usize, len: usize, lands: bool) -> bool {
    if !holds(src as u64, len as u64) {
        return false;
    }
    let k = if lands { 2 } else { 4 };
    COPIES[k].fetch_add(1, Relaxed);
    COPIES[k + 1].fetch_add(len as u64, Relaxed);
    check::read_now(src as u64, len as u64);
    true
}

/// A title copy the processor does at a submission (`Step::Copy`): counted where it reads
/// or writes the pool, the first few said. Nothing is changed by the counting.
pub(crate) fn step_copy(dst: usize, src: usize, len: usize) {
    for (i, at, what) in [(6, src, "reads the pool through the bus, maybe before the card wrote it"), (8, dst, "writes the pool at the submission, where lists in the air still read")] {
        if touches(at as u64, len as u64) {
            COPIES[i + 1].fetch_add(len as u64, Relaxed);
            if COPIES[i].fetch_add(1, Relaxed) < 16 {
                tracing::warn!(dst = format_args!("{dst:#x}"), src = format_args!("{src:#x}"), len, what, "own heap: a title copy is done by the processor at the submission");
            }
        }
    }
}

/// What becomes of a refresh the heap pass found for a list (`HostList::take_coming`).
pub(crate) enum Coming {
    /// Nothing: the copy is the pool itself.
    Nothing,
    /// [`card_refresh`] at the submission: another copy over the pool's memory.
    Card,
}

/// The heap pass asks for `[from, to)` of `copy` to be current. `None`: not the pool's
/// memory, or no switch; the caller goes on as before.
pub(crate) fn coming(copy: &Arc<Shadow>, from: u64, to: u64) -> Option<Coming> {
    if from >= to || !wanted() {
        return None;
    }
    if crate::cardua::is_pool(copy.id()) {
        return Some(Coming::Nothing);
    }
    (crate::cardua::inside(from, to - from) && copy.offset_in(from).is_some()).then_some(Coming::Card)
}

/// Per frame-rate line: other copies over the pool's memory given their bytes on the card,
/// ahead of a submission and at their place in a list; their bytes; shader writes declared
/// on such copies and their bytes; landings into the pool's memory and their bytes.
static BESIDE: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// At a submission: `[from, to)` of `copy`, another copy over the pool's memory, gets its
/// bytes from the pool on the card, ahead of the submission's lists.
pub(crate) fn card_refresh(copy: &Arc<Shadow>, from: u64, to: u64) {
    let (_, hi) = crate::cardua::span();
    let n = (to - from).min(copy.left(from)).min(hi.saturating_sub(from));
    if n == 0 {
        return;
    }
    let Some((pool, off)) = crate::cardua::place(from, n) else { return };
    check::read_now(from, n);
    push(Entry { to: copy.buffer.clone(), at: copy.offset(from), from: pool, off, n });
    BESIDE[0].fetch_add(1, Relaxed);
    BESIDE[2].fetch_add(n, Relaxed);
}

/// A copy other than the pool's over the pool's memory (a view's own bytes,
/// `crate::shadow::exact`) is asked to be current for `list`: its bytes are copied from the
/// pool on the card at this place of the list (once a list). False: not the pool's memory,
/// or no switch; the caller goes on.
pub(crate) fn from_heap(copy: &Arc<Shadow>, list: &crate::host::HostList, address: u64, len: u64) -> bool {
    if !holds(address, 1) || crate::cardua::is_pool(copy.id()) {
        return false;
    }
    let Some(host) = crate::host::host() else {
        return false;
    };
    if copy.offset_in(address).is_none() {
        return false;
    }
    let (_, hi) = crate::cardua::span();
    let n = len.max(1).min(copy.left(address)).min(hi.saturating_sub(address));
    let Some((pool, off)) = crate::cardua::place(address, n) else {
        return false;
    };
    if !list.refresh_new(copy, address as usize, n as usize) {
        return true;
    }
    read_by(list, address, n);
    list.keep_copy(copy);
    // SAFETY: an open list; live buffers (the list keeps the copy, the pool stands for
    // good), both ranges inside them.
    unsafe {
        crate::host::place::wait_for_all(host, &list.list);
        list.list.CopyBufferRegion(&copy.buffer, copy.offset(address), &pool, off, n);
        crate::host::place::wait_for_all(host, &list.list);
    }
    BESIDE[1].fetch_add(1, Relaxed);
    BESIDE[2].fetch_add(n, Relaxed);
    true
}

/// Shader writes are declared on a copy that is not in place, over `[address, address +
/// len)`: counted if that is the pool's memory (they land in it through the processor, late
/// for the lists behind them).
#[inline]
pub(crate) fn wrote_beside(address: u64, len: u64) {
    if touches(address, len) {
        BESIDE[3].fetch_add(1, Relaxed);
        BESIDE[4].fetch_add(len, Relaxed);
    }
}

/// What shaders wrote is about to go into title memory at `[at, at + len)`: counted if
/// that is the pool's memory.
#[inline]
pub(crate) fn landing(at: usize, len: usize) {
    if touches(at as u64, len as u64) {
        BESIDE[5].fetch_add(1, Relaxed);
        BESIDE[6].fetch_add(len as u64, Relaxed);
    }
}

/// Per frame-rate line: the layer's own copies of title memory out of the pool on the
/// processor (reads, bytes, nanoseconds), and texture uploads read out of it (reads,
/// bytes).
static READS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// The layer is about to copy title memory at `src` on the processor: the time now, if
/// that is the pool with the switch.
#[inline]
pub(crate) fn read_begin(src: usize) -> Option<std::time::Instant> {
    holds(src as u64, 1).then(std::time::Instant::now)
}

/// The copy begun at `began` is done: `len` bytes.
#[inline]
pub(crate) fn read_end(len: usize, began: Option<std::time::Instant>) {
    let Some(began) = began else { return };
    READS[0].fetch_add(1, Relaxed);
    READS[1].fetch_add(len as u64, Relaxed);
    READS[2].fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
}

/// A texture's host copy is brought up to date from `[at, at + n)` of title memory: counted
/// if that is the pool (a read through the bus), the first few said. None is expected:
/// textures take their memory from the title's heap as before.
pub(crate) fn texture_read(at: usize, n: usize) {
    if !touches(at as u64, n as u64) {
        return;
    }
    READS[4].fetch_add(n as u64, Relaxed);
    if READS[3].fetch_add(1, Relaxed) < 16 {
        tracing::warn!(at = format_args!("{at:#x}"), bytes = n, "own heap: a texture of the title's in the pool is read on the processor, through the bus");
    }
}

/// Per frame-rate line: DirectStorage requests written straight into the pool (address
/// destinations): compressed ones (the inflater reads its own output back for matches, through
/// the bus) and their bytes, uncompressed ones and their bytes.
static STREAMED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// DirectStorage is about to write `len` bytes at `at` (an address destination); `compressed`:
/// decoded there (zlib or BCPack). Counted if that is the pool's memory, the first few said.
pub fn streamed_into(at: usize, len: usize, compressed: bool) {
    if !touches(at as u64, len as u64) {
        return;
    }
    let k = if compressed { 0 } else { 2 };
    STREAMED[k + 1].fetch_add(len as u64, Relaxed);
    if STREAMED[k].fetch_add(1, Relaxed) < 8 && compressed {
        tracing::warn!(at = format_args!("{at:#x}"), len, "own heap: a compressed DirectStorage request is decoded straight into the pool (card memory read back through the bus)");
    }
}

/// What a copy of write-combined title memory is that the processor still refreshes: the
/// pool did not take its memory. Pure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Left {
    /// A title buffer's copy the card was declared to write (shaders, or a title copy at its
    /// place): `VICTORY_CARD_UA`'s kind of buffer, not this switch's.
    CardWritten = 0,
    /// A title buffer's copy the card was never declared to write, bigger than the pool's
    /// biggest buffer.
    TooBig = 1,
    /// A title buffer's copy the card was never declared to write, small enough for the pool:
    /// its creation was refused for another reason, or never reached the pool's decision.
    Missed = 2,
    /// A window of title memory outside the buffers the layer knows, card-written.
    WindowCardWritten = 3,
    /// Such a window the card was never declared to write: memory that is no buffer object's.
    Window = 4,
}

/// [`Left`] of a copy: `window` and `written` as the copy says, `len` its bytes, `most` the
/// pool's biggest buffer.
pub(crate) fn left_class(window: bool, written: bool, len: u64, most: u64) -> Left {
    match (window, written) {
        (true, true) => Left::WindowCardWritten,
        (true, false) => Left::Window,
        (false, true) => Left::CardWritten,
        (false, false) if len > most => Left::TooBig,
        (false, false) => Left::Missed,
    }
}

/// Per frame-rate line, by [`Left`]: refreshes, bytes asked, bytes copied.
static LEFT: [[AtomicU64; 3]; 5] = [const { [const { AtomicU64::new(0) }; 3] }; 5];

/// The processor refreshed `[from, to)` of `shadow` and copied `copied` bytes (where the
/// account books its refresh rows): counted by what the copy is, if the title memory is
/// write-combined.
///
/// That is **every** write-combined region of the title's, not the general heap alone: the
/// sum of the classes is the account's refresh rows of all of them together (measured, runs
/// `20261129-041633-combined7c` and `20261129-054523-combined8`: 599.7 and 616.1 a frame,
/// of which the heap's rows are 381.9 and 393.5 and a second region's the rest;
/// `re_notes/ownheap.md` 13.1). The line by region and the table by maker ([`named`]) say
/// which region and whose buffer.
pub(crate) fn left(shadow: &Shadow, from: usize, to: usize, copied: usize) {
    if !wanted() || to <= from || !crate::shadow::is_write_combined(from as u64, (to - from) as u64) {
        return;
    }
    let class = left_class(shadow.is_window(), shadow.written(), shadow.span().1, crate::cardua::heap_most());
    let cells = &LEFT[class as usize];
    cells[0].fetch_add(1, Relaxed);
    cells[1].fetch_add((to - from) as u64, Relaxed);
    cells[2].fetch_add(copied as u64, Relaxed);
    named::refreshed(class, from, to, copied, shadow.span().1);
}

/// The world began (`crate::portline::presented`): the table by maker counts from here.
pub(crate) fn world_began() {
    named::world_began();
}

/// For `crate::cardua::allocating`: the creation of `object` asks the pool for its memory
/// on this thread ([`refused`] books a refusal to its maker).
#[inline]
pub(crate) fn asking(object: usize) {
    named::asking(object);
}

/// For `crate::cardua`: the pool refuses the creation that asks on this thread `bytes` bytes
/// for `why`.
#[inline]
pub(crate) fn refused(why: &'static str, bytes: u64) {
    named::refused(why, bytes);
}

/// With the port line (`when` as it says it): at the close request and at the run's end,
/// the table of what the pool did not take by maker, and its refusals by maker.
pub(crate) fn named_line(when: &str) {
    if !when.starts_with("every") {
        named::write(when, crate::portline::world_frames());
    }
}

/// Per frame-rate line: lists of copies sent ahead of submissions, and their copies.
static BATCHES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The copies the card does ahead of a submission's lists, in a closed list.
pub(crate) struct Batch {
    pub(crate) list: ID3D12GraphicsCommandList,
    allocator: ID3D12CommandAllocator,
    kept: Vec<ID3D12Resource>,
}

/// Records `entries` into `list` (reset on `allocator`) and closes it.
///
/// # Safety
/// A list and an allocator whose last commands the card has run (or new); live buffers;
/// every copy inside both of its buffers, and no copy from a buffer into itself.
unsafe fn record(allocator: &ID3D12CommandAllocator, list: &ID3D12GraphicsCommandList, entries: &[Entry]) -> windows::core::Result<()> {
    // SAFETY: the caller's. The sources (the pool, the owned buffer) are only read here
    // and the destinations only written: each is promoted from the common state by its
    // first use and falls back to it when the list has run.
    unsafe {
        allocator.Reset()?;
        list.Reset(allocator, None)?;
        for e in entries {
            list.CopyBufferRegion(&e.to, e.at, &e.from, e.off, e.n);
        }
        list.Close()
    }
}

/// For a submission about to go to the host queue (`completed`: the host fence's value the
/// card has passed): one closed list of the fills and copies noted since the last, if any.
/// The caller executes it in a submission of its own ahead of the submission's lists,
/// behind the owned buffer's, and says with [`sent`] which fence value follows it.
pub(crate) fn take_batch(device: &ID3D12Device, completed: u64) -> Option<Batch> {
    if !wanted() {
        return None;
    }
    let mut guard = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    let lists = guard.as_mut()?;
    while lists.flying.front().is_some_and(|f| f.fence <= completed) {
        let Some(f) = lists.flying.pop_front() else { break };
        lists.free.push(f.list);
    }
    if lists.pending.is_empty() {
        return None;
    }
    let entries = std::mem::take(&mut lists.pending);
    let (allocator, list) = match lists.free.pop() {
        Some(l) => l,
        None => {
            // SAFETY: plain object creation.
            let made = unsafe {
                (|| -> windows::core::Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList)> {
                    let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                    let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                    list.Close()?;
                    Ok((allocator, list))
                })()
            };
            match made {
                Ok(l) => l,
                Err(e) => crate::host::fail(format_args!("own heap: no list for the copies out of the pool ({e})")),
            }
        }
    };
    // SAFETY: a list and allocator of ours whose last batch the card has passed (or new);
    // the entries hold their buffers; each lies inside both (checked where it was noted),
    // and none copies a buffer into itself (a fill's destination is a list's constants, a
    // copy's a view's own bytes).
    if let Err(e) = unsafe { record(&allocator, &list, &entries) } {
        crate::host::fail(format_args!("own heap: the copies out of the pool could not be recorded ({e})"));
    }
    BATCHES[0].fetch_add(1, Relaxed);
    BATCHES[1].fetch_add(entries.len() as u64, Relaxed);
    Some(Batch { list, allocator, kept: entries.into_iter().flat_map(|e| [e.to, e.from]).collect() })
}

/// The batch went to the host queue; the card has run it when the host fence has passed
/// `fence`.
pub(crate) fn sent(batch: Batch, fence: u64) {
    if let Some(lists) = LISTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        lists.flying.push_back(Flying { fence, list: (batch.allocator, batch.list), _kept: batch.kept });
    }
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !wanted() || crate::cardua::span().1 == 0 {
        return;
    }
    let f = frames.max(1e-9);
    let take = |cells: &[AtomicU64]| -> Vec<f64> { cells.iter().map(|c| c.swap(0, Relaxed) as f64 / f).collect() };
    let kb = |v: f64| v / 1024.0;
    let (fills, copies, beside, reads, batches) = (take(&FILLS), take(&COPIES), take(&BESIDE), take(&READS), take(&BATCHES));
    tracing::info!(
        "own heap (VICTORY_OWN_HEAP), constant fills out of the pool per frame: {:.1} on the card from the pool ({:.1} KB); {:.1} from the bytes the processor took for a copy of the same submission; \
         {:.1} on the card from such a copy's source; {:.1} EARLY (read ahead of a copy of the same submission: to be 0); {:.1} left to the processor ({:.1} KB: through the bus, maybe early; to be 0); \
         lists of copies ahead of submissions {:.1} with {:.1} copies",
        fills[0],
        kb(fills[1]),
        fills[2],
        fills[3],
        fills[4],
        fills[5],
        kb(fills[6]),
        batches[0],
        batches[1],
    );
    tracing::info!(
        "own heap, title copies per frame: {:.1} into the pool at their place ({:.1} KB, title memory not written at the submission); {:.1} out of it at their place, left to the landing ({:.1} KB); \
         {:.1} out of it at their place but read by the processor all the same ({:.1} KB; to be 0); by the processor at the submission: {:.1} out of it ({:.1} KB) and {:.1} into it ({:.1} KB), both to be 0",
        copies[0],
        kb(copies[1]),
        copies[2],
        kb(copies[3]),
        copies[4],
        kb(copies[5]),
        copies[6],
        kb(copies[7]),
        copies[8],
        kb(copies[9]),
    );
    tracing::info!(
        "own heap, other copies over the pool's memory per frame: {:.1} given their bytes on the card ahead of a submission, {:.1} at their place ({:.1} KB); shader writes declared on such copies {:.1} ({:.1} KB) and landings into the pool {:.1} ({:.1} KB), both to be 0; \
         the layer's own reads of the pool on the processor (each through the bus; to be 0): {:.1} copies of title memory, {:.1} KB, {:.3} ms; {:.1} texture uploads, {:.1} KB",
        beside[0],
        beside[1],
        kb(beside[2]),
        beside[3],
        kb(beside[4]),
        beside[5],
        kb(beside[6]),
        reads[0],
        kb(reads[1]),
        reads[2] / 1e6,
        reads[3],
        kb(reads[4]),
    );
    let streamed = take(&STREAMED);
    tracing::info!(
        "own heap, DirectStorage requests written straight into the pool per frame: {:.1} compressed ({:.1} KB, decoded in card memory: the inflater reads its output back through the bus), {:.1} uncompressed ({:.1} KB)",
        streamed[0],
        kb(streamed[1]),
        streamed[2],
        kb(streamed[3]),
    );
    let left: Vec<Vec<f64>> = LEFT.iter().map(|cells| take(cells)).collect();
    tracing::info!(
        "own heap, what the pool did NOT take: refreshes the processor still does of copies of write-combined title memory, per frame (KB asked, KB copied): \
         buffers the card writes (shaders or a title copy at its place: VICTORY_CARD_UA's kind) {:.1} ({:.1}, {:.1}); buffers the card never wrote, bigger than the pool's biggest ({} KB) {:.1} ({:.1}, {:.1}); \
         buffers the card never wrote, small enough (refused for another reason or never asked at their creation: see the pool's refusals since the start) {:.1} ({:.1}, {:.1}); \
         windows outside the buffers the layer knows: card-written {:.1} ({:.1}, {:.1}), never {:.1} ({:.1}, {:.1})",
        left[0][0],
        kb(left[0][1]),
        kb(left[0][2]),
        crate::cardua::heap_most() >> 10,
        left[1][0],
        kb(left[1][1]),
        kb(left[1][2]),
        left[2][0],
        kb(left[2][1]),
        kb(left[2][2]),
        left[3][0],
        kb(left[3][1]),
        kb(left[3][2]),
        left[4][0],
        kb(left[4][1]),
        kb(left[4][2]),
    );
    named::log(frames);
    check::log(frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_the_pool_did_not_take_is_classed_by_what_it_is() {
        let most = 16 << 20;
        assert_eq!(left_class(false, true, 4096, most), Left::CardWritten);
        assert_eq!(left_class(false, true, 64 << 20, most), Left::CardWritten, "its size does not matter: not this switch's kind");
        assert_eq!(left_class(false, false, most + 1, most), Left::TooBig);
        assert_eq!(left_class(false, false, most, most), Left::Missed, "the pool takes a buffer of exactly its biggest");
        assert_eq!(left_class(true, true, 4 << 20, most), Left::WindowCardWritten);
        assert_eq!(left_class(true, false, 4 << 20, most), Left::Window);
    }

    #[test]
    fn the_budget_holds_the_pool_beside_the_rest_or_it_is_refused() {
        let mb = |n: u64| n << 20;
        // This PC's card in run combined3 (measured: 11,316 MB budget), the default pool
        // and the largest.
        assert!(fits(mb(11_316), mb(13), mb(512), mb(8_400)));
        assert!(fits(mb(11_316), mb(2_000), mb(2_900), mb(8_400)));
        assert!(!fits(mb(11_316), mb(2_000), mb(4_095), mb(8_400)));
        // An 8 GB card: refused.
        assert!(!fits(mb(7_600), mb(13), mb(512), mb(8_400)));
        // What is in use counts when it is more than the rest kept.
        assert!(!fits(mb(11_316), mb(11_000), mb(512), mb(8_400)));
        assert!(fits(mb(11_316), mb(10_804), mb(512), mb(8_400)));
        // Exactly full fits; one byte more does not; no overflow.
        assert!(fits(mb(100), 0, mb(40), mb(60)));
        assert!(!fits(mb(100), 0, mb(40) + 1, mb(60)));
        assert!(!fits(u64::MAX, u64::MAX, 1, 0));
    }

    fn write(dst: usize, len: usize, card: Option<usize>) -> Write {
        Write { dst, len, source: card.map_or_else(|| Source::Bytes((0..len).map(|i| i as u8).collect()), Source::Card) }
    }

    #[test]
    fn a_read_sees_the_last_copy_that_writes_it() {
        let writes = [write(0x1000, 0x100, None), write(0x2000, 0x40, Some(0x9000)), write(0x1080, 0x100, Some(0x7000))];
        // Nothing writes it.
        assert_eq!(written_by(&writes, 0x3000, 0x10), Written::Nothing);
        assert_eq!(written_by(&writes, 0x0f00, 0x100), Written::Nothing);
        assert_eq!(written_by(&[], 0x1000, 0x10), Written::Nothing);
        // Wholly inside one copy: that copy and the offset in it.
        assert_eq!(written_by(&writes, 0x2010, 0x20), Written::Whole(1, 0x10));
        // The first copy's start, which the third does not reach.
        assert_eq!(written_by(&writes, 0x1000, 0x80), Written::Whole(0, 0));
        // Where the third (later) copy lies over the first: the third.
        assert_eq!(written_by(&writes, 0x10c0, 0x40), Written::Whole(2, 0x40));
        // Across the later copy's start: part of it is the later copy's, part the earlier's.
        assert_eq!(written_by(&writes, 0x1040, 0x80), Written::Part);
        // Across a copy's end.
        assert_eq!(written_by(&writes, 0x2030, 0x20), Written::Part);
        // A read without a length is one byte.
        assert_eq!(written_by(&writes, 0x203f, 0), Written::Whole(1, 0x3f));
        assert_eq!(written_by(&writes, 0x2040, 0), Written::Nothing);
        // Only the copies before a place count for it.
        assert_eq!(written_by(&writes[..2], 0x10c0, 0x40), Written::Whole(0, 0xc0));
    }

    #[test]
    fn a_fill_behind_a_copy_takes_what_the_copy_puts() {
        // No copy writes it: the pool itself, ahead of the lists.
        assert_eq!(plan(&[], 0x5000, 0x40), Plan::Card(0x5000));
        let writes = [
            // 0: bytes the processor took, into 0x1000.
            write(0x1000, 0x100, None),
            // 1: out of 0x1000 (what copy 0 put) into 0x2000.
            write(0x2000, 0x80, Some(0x1040)),
            // 2: out of memory no copy of the submission writes, into 0x3000.
            write(0x3000, 0x40, Some(0x9000)),
            // 3: out of 0x3000 (what copy 2 put) into 0x4000.
            write(0x4000, 0x40, Some(0x3000)),
            // 4: over part of what copy 0 wrote.
            write(0x10c0, 0x100, Some(0x7000)),
        ];
        assert_eq!(plan(&writes, 0x5000, 0x40), Plan::Card(0x5000));
        // Behind copy 0 alone: its bytes at the fill's offset.
        let expect: Vec<u8> = (0x10..0x30).map(|i| i as u8).collect();
        assert_eq!(plan(&writes, 0x1010, 0x20), Plan::Bytes(&expect));
        // Behind copy 1, which copied out of what copy 0 put: copy 0's bytes, at the offset
        // of the offset (0x1040 + 0x8 into copy 0).
        let expect: Vec<u8> = (0x48..0x58).map(|i| i as u8).collect();
        assert_eq!(plan(&writes, 0x2008, 0x10), Plan::Bytes(&expect));
        // Behind copy 3, out of copy 2, out of memory nothing here writes: that memory on
        // the card, at the fill's offset.
        assert_eq!(plan(&writes, 0x4010, 0x20), Plan::Card(0x9010));
        // Behind copy 4, which lies over the end of copy 0: its source.
        assert_eq!(plan(&writes, 0x10c0, 0x40), Plan::Card(0x7000));
        // Across the start of copy 4: one part is copy 4's, the other copy 0's.
        assert!(matches!(plan(&writes, 0x1080, 0x80), Plan::Early(_)));
        // A copy counts only for what stands behind it: copy 1 took copy 0's bytes as they
        // were, though copy 4 wrote over some of them later (copy 1's last 0x10 bytes come
        // from 0x10b0..0x10c0, just ahead of where copy 4 wrote).
        let expect: Vec<u8> = (0xb0..0xc0).map(|i| i as u8).collect();
        assert_eq!(plan(&writes, 0x2070, 0x10), Plan::Bytes(&expect));
        // A chain deeper than is followed is said, not guessed.
        let chain: Vec<Write> = (0..12usize).map(|i| write(0x1_0000 * (i + 2), 0x40, Some(0x1_0000 * (i + 1)))).collect();
        assert!(matches!(plan(&chain, 0x1_0000 * 13, 0x40), Plan::Early(_)));
        assert_eq!(plan(&chain[..4], 0x1_0000 * 5 + 8, 0x10), Plan::Card(0x1_0000 + 8));
    }

    #[test]
    fn nothing_is_the_pools_without_the_switch() {
        // (The tests run without `VICTORY_OWN_HEAP`: every seam leaves its caller alone.)
        if wanted() {
            return;
        }
        assert!(!holds(0x21a_2f96_0000, 0x100) && !is_heap(0) && !is_heap(7));
        assert_eq!(moved(), (0, 0));
        assert!(read_begin(0x21a_2f96_0000).is_none());
        assert!(pool_size(512 << 20).is_none());
        assert!(!copied_out(0x21a_2f96_0000, 0x100, true));
        let mut writes = Vec::new();
        assert!(!fill(0, 0x21a_2f96_0000, 0x100, None, &writes));
        // (A copy is noted whatever lies there: the caller asks `holds` first.)
        copied_into(&mut writes, 0x10, 0x20, 4, Some(vec![1, 2, 3, 4]));
        assert_eq!(written_by(&writes, 0x11, 2), Written::Whole(0, 1));
        assert_eq!(plan(&writes, 0x11, 2), Plan::Bytes(&[2, 3]));
    }

    /// The list of copies ahead of a submission, on the card the tests run on: out of a
    /// buffer made as the pool is (card memory the processor maps, written through the
    /// mapping) into buffers the processor reads, in one list, each at its own place.
    #[test]
    fn the_card_copies_out_of_mapped_card_memory_what_the_processor_wrote_there() {
        use windows::core::Interface;
        let Some(host) = crate::host::host() else {
            println!("no host device: not run");
            return;
        };
        if !host.mapped_card_memory() {
            println!("no card memory the processor maps on this device: not run");
            return;
        }
        const BYTES: usize = 4 << 20;
        let Some((pool, data)) = host.mapped_card_buffer(BYTES as u64, true) else {
            println!("a buffer in card memory the processor maps was refused: not run");
            return;
        };
        let byte = |i: usize| (i * 7 + 3) as u8;
        // SAFETY: the mapping holds the buffer.
        let all = unsafe { std::slice::from_raw_parts_mut(data, BYTES) };
        for (i, b) in all[0x1_2340..0x1_2340 + 4096].iter_mut().enumerate() {
            *b = byte(i);
        }
        let (constants, constants_data) = host.shared_buffer(64 << 10).expect("a buffer both sides write");
        let (view, view_data) = host.shared_buffer(64 << 10).expect("a buffer both sides write");
        let entries = [
            // A fill of 256 bytes, a second one behind it in the same room, a view's bytes.
            Entry { to: constants.clone(), at: 512, from: pool.clone(), off: 0x1_2340, n: 256 },
            Entry { to: constants.clone(), at: 768, from: pool.clone(), off: 0x1_2340 + 1024, n: 512 },
            Entry { to: view.clone(), at: 0, from: pool.clone(), off: 0x1_2340 + 16, n: 4000 },
        ];
        // SAFETY: plain creation; a new list and allocator; live buffers, ranges inside them.
        unsafe {
            let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
            let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            list.Close().unwrap();
            record(&allocator, &list, &entries).expect("recorded");
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            let began = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 && began.elapsed().as_secs() < 10 {
                std::thread::yield_now();
            }
            assert!(fence.GetCompletedValue() >= 1, "the card ran the list");
            let got = |data: *mut u8, at: usize, n: usize| std::slice::from_raw_parts(data.add(at).cast_const(), n);
            assert!(got(constants_data, 512, 256).iter().enumerate().all(|(i, &b)| b == byte(i)), "the first fill");
            assert!(got(constants_data, 768, 512).iter().enumerate().all(|(i, &b)| b == byte(i + 1024)), "the second fill");
            assert!(got(view_data, 0, 4000).iter().enumerate().all(|(i, &b)| b == byte(i + 16)), "the view's bytes");
        }
    }
}
