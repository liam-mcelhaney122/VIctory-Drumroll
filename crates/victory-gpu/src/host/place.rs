//! The title's buffer copies, done on the card at their place in the list
//! (`VICTORY_COPIES_IN_PLACE`, on by default; `0`: all at submission, on the
//! CPU, as before).
//!
//! A buffer copy was done in title memory when its list was submitted, before
//! any draw of the submission ran, and the host copies refreshed after it.
//! That is another order than the list's: draws ahead of the copy read what
//! it put; of two copies to the same bytes with a draw behind each, both
//! draws read the second; a source that a dispatch of the same submission
//! writes first was read as it was before it; and a destination the
//! submissions in the air still read changed under them (where its host copy
//! has one side only, `crate::shadow::card_all`).
//!
//! Now the list copies, in the destination's host copy: out of the source's
//! host copy where shaders write that one, else out of upload memory of the
//! list that takes the source's bytes when the list is submitted (a source
//! shaders never wrote is the title's CPU's, or a copy's put there earlier in
//! the submission). What is written there is a shader's write from then on:
//! the bytes are declared, and what the card made of them is put into title
//! memory before the title is told of the submission.
//!
//! Title memory takes the copy at submission as well, as it did: fills of
//! upload memory, textures and host copies that lie over the same bytes read
//! it there. The reference of the destination's host copy takes the same
//! bytes ([`Shadow::placed_copy`]), so what the landing finds is what the card
//! made of them afterwards (a counter copied to zero and counted up; a source
//! that a shader wrote in between), and nothing is sent up over it. Where
//! flights in the air may write the source or the destination this is left to
//! the landing: what they wrote is not in title memory yet, and what they
//! will put there must not stand over this copy's bytes. If a step of the
//! submission reads the destination on the CPU, it waits for them instead
//! ([`Placed::waits`]).
//!
//! Copies to memory that has no host copy yet are done as before: nothing on
//! the card has read or written it. So are those of more than 8 MiB out of
//! memory shaders do not write (streaming).

use super::*;
use crate::shadow::Shadow;

pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_COPIES_IN_PLACE").is_none_or(|v| v != "0"))
}

/// The most bytes copied out of memory shaders do not write.
const MOST: usize = 8 << 20;

/// Since the last frame-rate line: copies at their place, their bytes, those
/// out of a host copy, and texture copies out of one.
pub(super) static STATS: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// What the CPU does at submission for a copy at its place in a list.
pub(super) struct Placed {
    pub(super) dst: usize,
    pub(super) src: usize,
    pub(super) len: usize,
    /// The destination's host copy.
    pub(super) shadow: std::sync::Arc<Shadow>,
    /// Upload memory the list copies from, to be given the source's bytes.
    from: Option<usize>,
}

impl Placed {
    /// Whether the source is taken on the CPU at submission (into the list's
    /// upload memory), not read out of a host copy by the card.
    pub(super) fn source_on_cpu(&self) -> bool {
        self.from.is_some()
    }

    /// Whether the card takes the source out of the owned buffer's mapping
    /// and the destination's title memory may be left to the landing
    /// (`crate::ownbuf::placed_lands`).
    ///
    /// The same out of the pool of buffers in card memory, with the heap's
    /// switch (`crate::ownheap`): the processor would read it through the bus.
    pub(super) fn source_on_card(&self) -> bool {
        self.from.is_none() && (crate::ownbuf::placed_lands(self.src, self.len) || crate::ownheap::holds(self.src as u64, self.len as u64))
    }

    /// At submission, for a copy whose destination is card memory the title
    /// maps (`crate::ownheap`): the list's upload memory takes the source's
    /// bytes if the card copies from there, and nothing else is done (title
    /// memory at the destination is what the card's copy writes). Gives the
    /// bytes if it took them.
    pub(super) fn take_source(&self) -> Option<Vec<u8>> {
        let to = self.from?;
        let mut bytes = vec![0u8; self.len];
        // (What is not there reads as zeros, as any copy's source.)
        copy_mapped(bytes.as_mut_ptr(), self.src as *const u8, self.len, false);
        // SAFETY: the list's own upload memory of that many bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to as *mut u8, self.len) };
        Some(bytes)
    }

    /// Whether flights that write `written` are waited for.
    pub(super) fn waits(&self, written: &[(usize, usize)]) -> Waits {
        let source = touches(written, self.src, self.src + self.len);
        if source && self.from.is_some() {
            return Waits::Yes;
        }
        match source || touches(written, self.dst, self.dst + self.len) {
            true => Waits::ForReaders,
            false => Waits::No,
        }
    }

    /// At submission, in the order of the steps: the list's upload memory
    /// takes the source's bytes and, if `free` (no flight in the air may write
    /// source or destination), title memory at the destination does. Gives
    /// the bytes if it took them.
    pub(super) fn prepare(&self, free: bool) -> Option<Vec<u8>> {
        if !free && self.from.is_none() {
            return None;
        }
        let mut bytes = vec![0u8; self.len];
        // (What is not there reads as zeros, as any copy's source.)
        let bus = crate::ownbuf::bus_begin(self.src);
        copy_mapped(bytes.as_mut_ptr(), self.src as *const u8, self.len, false);
        crate::ownbuf::bus_end(crate::ownbuf::Bus::Placed, self.len, bus);
        crate::ownbuf::bus_probe(self.src, self.len);
        if let Some(to) = self.from {
            // SAFETY: the list's own upload memory of that many bytes.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to as *mut u8, self.len) };
        }
        if !free {
            return None;
        }
        copy_mapped(self.dst as *mut u8, bytes.as_ptr(), self.len, true);
        // (Into the view heap: its records beside it get the bytes too.)
        // SAFETY: the bytes just copied.
        unsafe { crate::port_descriptors::side_copied_as(self.dst as u64, bytes.as_ptr(), self.src as u64, self.len) };
        crate::watch::wrote(self.dst, self.len);
        // (The owned buffer's mapping is all there, and is not read back.)
        if self.len > 0 && crate::ownbuf::redirect_in_mapping(self.dst) && crate::ownbuf::redirect_in_mapping(self.dst + self.len - 1) {
            return Some(bytes);
        }
        // Title memory that is not all there was left alone.
        let mut there = vec![0u8; self.len];
        (read_into(self.dst as *const u8, &mut there) && there == bytes).then_some(bytes)
    }
}

/// What the steps of `runs` read on the processor (the kinds [`read_by`]
/// knows: a copy at its place with its source taken on the processor, a
/// buffer copy, a fill, a texture, a step of ours that names its range), in
/// order and joined: for the copies at their place out of the owned buffer's
/// mapping, whose destination is left to the landing unless one of these
/// reads it ([`Placed::source_on_card`]). Empty if no list has such a copy.
pub(super) fn cpu_reads(runs: &[&HostList]) -> Vec<(usize, usize)> {
    let any = runs.iter().any(|list| list.deferred().copies.iter().any(|s| matches!(s, Step::Placed(p) if p.source_on_card())));
    let mut ranges = Vec::new();
    if !any {
        return ranges;
    }
    for list in runs {
        let read: Vec<(usize, usize)> = list
            .deferred()
            .copies
            .iter()
            .filter_map(|step| match step {
                Step::Placed(p) => p.from.is_some().then_some((p.src, p.src + p.len)),
                &Step::Copy(_, src, len) | &Step::Fill(_, src, len, _) => Some((src, src + len)),
                Step::Texture(staging) => {
                    let (at, len) = staging.memory();
                    Some((at, at + len))
                }
                Step::Host(_, (from, to)) => Some((*from, *to)),
                _ => None,
            })
            .collect();
        join_ranges(&mut ranges, read);
    }
    ranges
}

/// Diagnostics, since the last frame line: copies at their place whose
/// destination the list declares written by the card although title memory
/// took the same bytes at submission (the source taken on the processor, no
/// flight writing source or destination, the bytes there after the copy), and
/// their bytes; the other copies at their place prepared; fills blocked by
/// flights that lie inside such a copy's destination; all fills blocked.
///
/// Why: in run `combined2` the submitting thread's waits for flights were
/// nearly all fills of 0xb0 to 0x230 bytes under a declared write of exactly
/// their bytes (`re_notes/submitpath.md` 3). If those writes are a copy's
/// whose bytes title memory already held, the fill read the right bytes
/// without the wait: the declaration alone made it wait.
#[cfg(feature = "diagnostics")]
pub(super) static TAKEN: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// The destinations of the latest copies counted in [`TAKEN`]'s first place,
/// (start, end), newest last; a copy at its place over the same bytes that
/// title memory did not take removes its entry.
#[cfg(feature = "diagnostics")]
static TAKEN_AT: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());
#[cfg(feature = "diagnostics")]
const TAKEN_MOST: usize = 4096;

/// A copy at its place was prepared at submission; `held`: title memory took
/// its bytes, so the card's copy puts nothing title memory does not hold.
#[cfg(feature = "diagnostics")]
pub(super) fn taken(dst: usize, len: usize, held: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if held {
        TAKEN[0].fetch_add(1, Relaxed);
        TAKEN[1].fetch_add(len as u64, Relaxed);
    } else {
        TAKEN[2].fetch_add(1, Relaxed);
    }
    let mut at = TAKEN_AT.lock().unwrap_or_else(|e| e.into_inner());
    note_taken(&mut at, (dst, dst + len), held);
}

/// [`taken`]'s list: `range` noted (held) or taken out (not). Pure.
#[cfg(feature = "diagnostics")]
fn note_taken(at: &mut Vec<(usize, usize)>, range: (usize, usize), held: bool) {
    at.retain(|r| !(r.0 < range.1 && range.0 < r.1));
    if held {
        if at.len() >= TAKEN_MOST {
            at.drain(..TAKEN_MOST / 2);
        }
        at.push(range);
    }
}

/// A fill of `[src, src + len)` waits for flights: counted, and whether it
/// lies inside the destination of a copy whose bytes title memory took.
#[cfg(feature = "diagnostics")]
pub(super) fn fill_blocked(src: usize, len: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    TAKEN[4].fetch_add(1, Relaxed);
    let at = TAKEN_AT.lock().unwrap_or_else(|e| e.into_inner());
    if inside(&at, src, src + len) {
        TAKEN[3].fetch_add(1, Relaxed);
    }
}

/// Whether `[from, to)` lies inside one of `at`. Pure.
#[cfg(feature = "diagnostics")]
fn inside(at: &[(usize, usize)], from: usize, to: usize) -> bool {
    at.iter().any(|r| r.0 <= from && to <= r.1)
}

/// Whether a copy waits for flights before its submission is prepared: not;
/// yes, as it takes a source on the CPU that they may write; or only if
/// another step of the submission reads its destination on the CPU.
pub(super) enum Waits {
    No,
    ForReaders,
    Yes,
}

/// Whether a step of `runs` reads on the CPU what one of their copies at its
/// place, ahead of it, waits for its readers ([`Waits::ForReaders`]) with. (A
/// reader ahead of the copy wants what was there before it, and the steps are
/// done in this order: `VICTORY_PLACED_READERS=0` counts those as well, as
/// before.)
pub(super) fn read_by(runs: &[&HostList], written: &[(usize, usize)]) -> bool {
    static ALL: OnceLock<bool> = OnceLock::new();
    let all = *ALL.get_or_init(|| std::env::var_os("VICTORY_PLACED_READERS").is_some_and(|v| v == "0"));
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let waits = |p: &Placed| matches!(p.waits(written), Waits::ForReaders);
    if all {
        for list in runs {
            let steps = &list.deferred().copies;
            let placed = steps.iter().filter_map(|s| if let Step::Placed(p) = s { Some(p) } else { None });
            let placed: Vec<_> = placed.filter(|p| waits(p)).map(|p| (p.dst, p.dst + p.len)).collect();
            join_ranges(&mut ranges, placed);
        }
    }
    runs.iter().any(|list| {
        list.deferred().copies.iter().any(|step| {
            // What reads, by kind ([`READERS`]).
            let (read, kind) = match step {
                Step::Placed(p) => {
                    let read = p.from.is_some() && touches(&ranges, p.src, p.src + p.len);
                    if !all && waits(p) {
                        join_ranges(&mut ranges, [(p.dst, p.dst + p.len)]);
                    }
                    (read, 0)
                }
                _ if ranges.is_empty() => (false, 0),
                &Step::Copy(_, src, len) => (touches(&ranges, src, src + len), 1),
                &Step::Fill(_, src, len, _) => (touches(&ranges, src, src + len), 2),
                Step::Texture(staging) => {
                    let (at, len) = staging.memory();
                    (touches(&ranges, at, at + len), 3)
                }
                Step::Host(_, (from, to)) => (touches(&ranges, *from, *to), 4),
                _ => (false, 0),
            };
            #[cfg(feature = "diagnostics")]
            if read {
                READERS[kind].fetch_add(1, Ordering::Relaxed);
            }
            let _ = kind;
            read
        })
    })
}

/// Diagnostics: the steps found reading what a copy at its place writes
/// ([`read_by`]) since the last frame line: another such copy, a buffer copy,
/// a fill, a texture, a step of ours.
#[cfg(feature = "diagnostics")]
pub(super) static READERS: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// Everything recorded so far is done, and seen, before what follows.
///
/// # Safety
/// An open list.
pub(crate) unsafe fn wait_for_all(host: &Host, list: &ID3D12GraphicsCommandList) {
    static ENHANCED: OnceLock<bool> = OnceLock::new();
    let enhanced = *ENHANCED.get_or_init(|| {
        let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
        // SAFETY: a feature structure of its size.
        let known = unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS12,
                (&raw mut o).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>() as u32,
            )
        };
        known.is_ok() && o.EnhancedBarriersSupported.as_bool()
    });
    // SAFETY: the caller's.
    unsafe {
        if enhanced && let Ok(list) = list.cast::<ID3D12GraphicsCommandList7>() {
            let all = [D3D12_GLOBAL_BARRIER {
                SyncBefore: D3D12_BARRIER_SYNC_ALL,
                SyncAfter: D3D12_BARRIER_SYNC_ALL,
                AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
                AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
            }];
            list.Barrier(&[D3D12_BARRIER_GROUP {
                Type: D3D12_BARRIER_TYPE_GLOBAL,
                NumBarriers: 1,
                Anonymous: D3D12_BARRIER_GROUP_0 {
                    pGlobalBarriers: all.as_ptr(),
                },
            }]);
            return;
        }
        let alias = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                    pResourceBefore: std::mem::ManuallyDrop::new(None),
                    pResourceAfter: std::mem::ManuallyDrop::new(None),
                }),
            },
        };
        let uav = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: std::mem::ManuallyDrop::new(None),
                }),
            },
        };
        list.ResourceBarrier(&[alias, uav]);
    }
}

/// The host copy of `[src, src + len)` if shaders write it: what it holds at
/// a place in a list is not what title memory holds at submission.
///
/// And the owned buffer, with `VICTORY_OWN_BUFFER_COPIES_CARD`: the card
/// copies out of it at the copy's place, so the layer does not read the
/// source on the processor (`crate::ownbuf::copies_card`).
///
/// And the pool of buffers in card memory, with the heap's switch
/// (`crate::ownheap`), always: what the card wrote there is nowhere else, and
/// the processor would read it through the bus, maybe before the card has
/// written it.
fn shaders_own(src: usize, len: usize) -> Option<std::sync::Arc<Shadow>> {
    crate::shadow::peek(src as u64, len as u64)
        .filter(|s| (s.written() && !s.in_place()) || crate::ownheap::is_heap(s.id()) || crate::ownbuf::copies_card(src as u64, len as u64))
}

impl HostList {
    /// Copies `len` bytes of title memory at `src` to `dst`, at this place of
    /// the list (see the file). `false` if it is to be done at submission.
    pub(crate) fn place_copy(&self, dst: usize, src: usize, len: usize) -> bool {
        if !on() {
            return false;
        }
        let Some(host) = host() else {
            return false;
        };
        // (A destination in place is title memory itself and is copied at
        // submission, as before; but the pool of buffers in card memory, with
        // the heap's switch, `crate::ownheap`, is the card's: the copy is done
        // there at its place, and never by the processor.)
        let found = crate::shadow::peek(dst as u64, len as u64).filter(|s| !s.in_place() || crate::ownheap::is_heap(s.id()));
        // Out of that pool into memory with no host copy yet: one is made, so
        // that the processor does not read the pool through the bus at
        // submission (the bytes land in title memory like a shader's).
        let found = match found {
            None if crate::ownheap::holds(src as u64, len as u64) => crate::shadow::find(dst as u64, len as u64).filter(|s| !s.in_place()),
            found => found,
        };
        let Some(to) = found else {
            crate::ownbuf::beside(crate::ownbuf::Beside::PlacedIn, dst as u64, src as u64, len as u64);
            return false;
        };
        let own = shaders_own(src, len);
        if own.is_none() {
            crate::ownbuf::beside(crate::ownbuf::Beside::PlacedOut, src as u64, dst as u64, len as u64);
        }
        let scratch = match &own {
            Some(_) => None,
            None if len <= MOST => match self.scratch_at(len as u64) {
                Some(scratch) => Some(scratch),
                None => return false,
            },
            None => return false,
        };
        let at = to.offset(dst as u64);
        // What the title's CPU wrote around and under it so far goes first.
        to.refresh(self, dst as u64, len as u64);
        // SAFETY (both): an open list; live buffers (the list holds the
        // copies and its scratch memory), ranges inside them.
        unsafe { wait_for_all(host, &self.list) };
        match (&own, &scratch) {
            (Some(from), _) => {
                from.refresh(self, src as u64, len as u64);
                let offset = from.offset(src as u64);
                if from.buffer.as_raw() == to.buffer.as_raw() {
                    let Some(between) = self.between(host, len as u64) else {
                        return false;
                    };
                    unsafe {
                        self.list.CopyBufferRegion(&between, 0, &from.buffer, offset, len as u64);
                        self.list.ResourceBarrier(&[transition(&between, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                        wait_for_all(host, &self.list);
                        self.list.CopyBufferRegion(&to.buffer, at, &between, 0, len as u64);
                    }
                } else {
                    unsafe { self.list.CopyBufferRegion(&to.buffer, at, &from.buffer, offset, len as u64) };
                }
                STATS[2].fetch_add(1, Ordering::Relaxed);
            }
            (None, Some((from, offset, _))) => unsafe {
                self.list.CopyBufferRegion(&to.buffer, at, from, *offset, len as u64);
            },
            (None, None) => return false,
        }
        unsafe { wait_for_all(host, &self.list) };
        STATS[0].fetch_add(1, Ordering::Relaxed);
        STATS[1].fetch_add(len as u64, Ordering::Relaxed);
        to.gpu_writes(self, dst as u64, len as u64);
        let mut deferred = self.deferred();
        deferred.copies.push(Step::Placed(Placed {
            dst,
            src,
            len,
            shadow: to,
            from: scratch.map(|s| s.2 as usize),
        }));
        deferred.title_written();
        self.wrote_title();
        self.changed_something();
        true
    }

    /// For a copy of `[src, src + len)` into a texture: a buffer (readable by
    /// copies) that holds what shaders wrote there, at this place of the list.
    /// `None` where shaders do not write it.
    pub(crate) fn place_source(&self, src: usize, len: usize) -> Option<ID3D12Resource> {
        if !on() {
            return None;
        }
        let host = host()?;
        let from = shaders_own(src, len)?;
        let between = self.between(host, len as u64)?;
        from.refresh(self, src as u64, len as u64);
        STATS[3].fetch_add(1, Ordering::Relaxed);
        // SAFETY: an open list; live buffers, ranges inside them.
        unsafe {
            wait_for_all(host, &self.list);
            self.list.CopyBufferRegion(&between, 0, &from.buffer, from.offset(src as u64), len as u64);
            self.list.ResourceBarrier(&[transition(&between, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            wait_for_all(host, &self.list);
        }
        Some(between)
    }

    /// A buffer on the card for this recording alone.
    fn between(&self, host: &Host, len: u64) -> Option<ID3D12Resource> {
        let buffer = host.uav_buffer(len.next_multiple_of(1 << 16))?;
        name(&buffer, || "bytes between copies".into());
        self.keep(&buffer);
        Some(buffer)
    }
}

#[cfg(test)]
mod tests {
    /// The destinations of taken copies: a later copy over the same bytes that
    /// title memory did not take removes the entry; a fill counts only inside.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn taken_destinations_are_kept_and_dropped() {
        let mut at = Vec::new();
        super::note_taken(&mut at, (0x100, 0x1d0), true);
        super::note_taken(&mut at, (0x400, 0x500), true);
        assert!(super::inside(&at, 0x100, 0x1d0));
        assert!(!super::inside(&at, 0xf0, 0x1d0));
        super::note_taken(&mut at, (0x180, 0x190), false);
        assert!(!super::inside(&at, 0x100, 0x1d0));
        assert!(super::inside(&at, 0x400, 0x480));
        for i in 0..super::TAKEN_MOST + 1 {
            super::note_taken(&mut at, (0x10000 + 16 * i, 0x10000 + 16 * i + 8), true);
        }
        assert!(at.len() <= super::TAKEN_MOST);
    }

    /// What copies with two sides cost to make (ignored: a measurement for
    /// `VICTORY_CARD_ALL`): buffers of 64 KiB on the card and in the PC's
    /// memory.
    #[test]
    #[ignore]
    fn small_buffers_cost() {
        let Some(host) = super::host() else {
            return;
        };
        const N: usize = 1000;
        let used = || host.video_memory().map_or(0, |m| m[1] >> 20);
        let before = used();
        let t = std::time::Instant::now();
        let card: Vec<_> = (0..N).map(|_| host.uav_buffer(1 << 16)).collect();
        let card_us = t.elapsed().as_micros() as f64 / N as f64;
        let after = used();
        let t = std::time::Instant::now();
        let pc: Vec<_> = (0..N).map(|_| host.shared_buffer(1 << 16)).collect();
        let pc_us = t.elapsed().as_micros() as f64 / N as f64;
        println!(
            "{N} buffers of 64 KiB: on the card {card_us:.0} us each, {} MB of its memory; in the PC's memory {pc_us:.0} us each",
            after.saturating_sub(before)
        );
        drop((card, pc));
    }
}
