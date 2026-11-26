//! Diagnostics: where the title created each of its buffers, and what the
//! bus traffic of the copies comes to per place of creation
//! (`VICTORY_BUFFER_SITES=1`; builds with diagnostics; off unless set).
//!
//! The question it answers: the layer guesses from watching which host
//! copies only shaders write (`crate::cardonly`). The title's own code knows,
//! per buffer, what it made it for, and the code that makes a buffer for
//! skinned vertices is other code, or passes other arguments, than the code
//! that makes one the CPU reads results from. This says, for each copy the
//! traffic report names, which call of the title made its buffer.
//!
//! What is recorded when the title makes a buffer (committed, placed in a
//! heap, or at an address of its own: `crate::resource`): the return
//! addresses of the call, [`DEPTH`] of them outside the runtime (the first is
//! the instruction after the title's call of the device method, the next are
//! its callers: the first one or two are usually wrappers), what it asked for
//! ([`Asked`]), the thread and the frame. And later: whether the buffer got a
//! host copy, a name if the title gives it one (`SetName`), its release.
//!
//! What is said: each copy of the traffic lines carries its buffer's place of
//! creation ([`of`]), and every [`EVERY`] traffic lines (and so last of all
//! near the end of a run) a summary since the start ([`summary`]): per place
//! of creation how many buffers, their bytes, and megabytes sent up and
//! fetched a frame, then the buffers that moved most with their places.
//!
//! Bounded: [`MOST_SITES`] places and [`MOST_BUFFERS`] buffers (under a
//! megabyte together). Places beyond that are counted as one; of the buffers
//! the released ones without traffic go first, the small ones next.

use std::collections::HashMap;
use std::sync::Mutex;

/// Return addresses kept of a creation, outside the runtime.
pub(crate) const DEPTH: usize = 6;
/// Distinct places of creation kept.
const MOST_SITES: usize = 512;
/// Buffers kept.
const MOST_BUFFERS: usize = 4096;
/// Distinct descriptions kept per place.
const MOST_ASKS: usize = 6;
/// Characters kept of a name.
const NAME: usize = 48;
/// Traffic lines between summaries (a line every five seconds or so).
const EVERY: u64 = 6;

/// Whether the record is kept.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_BUFFER_SITES").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::warn!(
                "buffer sites (VICTORY_BUFFER_SITES): every buffer the title makes is recorded with the call that made it; the traffic lines name it, \
                 and a summary per place of creation follows every {EVERY} of them"
            );
        }
        on
    })
}

/// How the title gave the buffer its memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) enum Backing {
    /// A committed resource: memory from the title's allocator, or ours.
    #[default]
    Committed,
    /// Placed in a heap made through the device, at an offset.
    Placed,
    /// At an address the title mapped itself.
    Address,
}

/// What the title asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) struct Asked {
    /// Where the buffer's memory is, and its bytes.
    pub(crate) start: u64,
    pub(crate) len: u64,
    /// The description's alignment and flags, the initial state (or layout).
    pub(crate) alignment: u64,
    pub(crate) flags: u32,
    pub(crate) state: u32,
    /// The heap's kind and flags (the default heap's for one at an address).
    pub(crate) heap_kind: u32,
    pub(crate) heap_flags: u32,
    pub(crate) backing: Backing,
    /// Placed: the offset in the heap.
    pub(crate) offset: u64,
}

impl Asked {
    /// Without what differs from buffer to buffer of one kind.
    fn kind(&self) -> Asked {
        Asked { start: 0, len: 0, offset: 0, ..*self }
    }

    fn said(&self) -> String {
        format!(
            "{} in heap kind {} flags {:#x}, resource flags {:#x}, state {:#x}, alignment {:#x}",
            match self.backing {
                Backing::Committed => "committed",
                Backing::Placed => "placed",
                Backing::Address => "at an address of the title's",
            },
            self.heap_kind,
            self.heap_flags,
            self.flags,
            self.state,
            self.alignment
        )
    }
}

/// A place of creation: one stack of the title's.
struct Site {
    stack: [usize; DEPTH],
    /// Buffers made here, those not released, those that got a host copy.
    made: u64,
    alive: u64,
    copied: u64,
    /// The bytes of all made, the shortest and the longest.
    bytes: u64,
    lens: (u64, u64),
    /// Bytes sent up and fetched, of its buffers' copies.
    moved: [u64; 2],
    /// The distinct descriptions ([`Asked::kind`]), each with how many.
    asks: Vec<(Asked, u64)>,
    /// Buffers made with a description beyond [`MOST_ASKS`].
    other_asks: u64,
}

/// A buffer the title made.
struct Created {
    site: u16,
    asked: Asked,
    resource: usize,
    thread: u32,
    frame: u64,
    /// How often a buffer was made at this address and length (with this one).
    times: u32,
    released: bool,
    copied: bool,
    name: Option<Box<str>>,
    moved: [u64; 2],
}

/// What is kept.
#[derive(Default)]
pub(crate) struct Book {
    sites: Vec<Site>,
    by_stack: HashMap<[usize; DEPTH], u16>,
    buffers: HashMap<(u64, u64), Created>,
    by_resource: HashMap<usize, (u64, u64)>,
    /// Buffers made, buffers put out of the record for room, names given.
    made: u64,
    put_out: u64,
    named: u64,
    /// Bytes moved by copies no kept buffer has: up, fetched; such copies seen.
    unknown: [u64; 2],
    unknown_copies: u64,
    /// Frames and lines of traffic so far.
    frames: f64,
    lines: u64,
}

/// The site that stands for every stack beyond [`MOST_SITES`].
const OTHER: [usize; DEPTH] = [usize::MAX; DEPTH];

impl Book {
    fn site(&mut self, stack: [usize; DEPTH]) -> u16 {
        if let Some(&i) = self.by_stack.get(&stack) {
            return i;
        }
        let stack = if self.sites.len() + 1 >= MOST_SITES { OTHER } else { stack };
        if let Some(&i) = self.by_stack.get(&stack) {
            return i;
        }
        let i = self.sites.len() as u16;
        self.sites.push(Site { stack, made: 0, alive: 0, copied: 0, bytes: 0, lens: (u64::MAX, 0), moved: [0; 2], asks: Vec::new(), other_asks: 0 });
        self.by_stack.insert(stack, i);
        i
    }

    /// The title made the buffer `resource` as `asked`, from `stack`.
    pub(crate) fn created(&mut self, resource: usize, asked: Asked, stack: [usize; DEPTH], thread: u32, frame: u64) {
        let i = self.site(stack);
        self.made += 1;
        let site = &mut self.sites[i as usize];
        site.made += 1;
        site.alive += 1;
        site.bytes += asked.len;
        site.lens = (site.lens.0.min(asked.len), site.lens.1.max(asked.len));
        match site.asks.iter().position(|(kind, _)| *kind == asked.kind()) {
            Some(at) => site.asks[at].1 += 1,
            None if site.asks.len() < MOST_ASKS => site.asks.push((asked.kind(), 1)),
            None => site.other_asks += 1,
        }
        let key = (asked.start, asked.len);
        let mut times = 1;
        // Another buffer at the same bytes before: this one stands for them.
        if let Some(was) = self.buffers.remove(&key) {
            times += was.times;
            self.by_resource.remove(&was.resource);
            if !was.released {
                let of = &mut self.sites[was.site as usize];
                of.alive = of.alive.saturating_sub(1);
            }
        }
        if self.buffers.len() >= MOST_BUFFERS {
            self.make_room();
        }
        self.buffers.insert(key, Created { site: i, asked, resource, thread, frame, times, released: false, copied: false, name: None, moved: [0; 2] });
        self.by_resource.insert(resource, key);
    }

    /// Puts an eighth of the buffers out: the released before the live, those
    /// without a copy and traffic before those with, the short before the long.
    fn make_room(&mut self) {
        let mut ranked: Vec<((bool, bool, u64), (u64, u64))> =
            self.buffers.iter().map(|(key, b)| ((!b.released, b.copied || b.moved != [0; 2], b.asked.len), *key)).collect();
        ranked.sort_unstable();
        for (_, key) in ranked.into_iter().take(MOST_BUFFERS / 8) {
            if let Some(b) = self.buffers.remove(&key) {
                self.by_resource.remove(&b.resource);
                self.put_out += 1;
            }
        }
    }

    /// The title released `resource`. Its record stays (the traffic of its
    /// last frames is still to be said) until room is needed.
    pub(crate) fn released(&mut self, resource: usize) {
        let Some(key) = self.by_resource.remove(&resource) else {
            return;
        };
        if let Some(b) = self.buffers.get_mut(&key)
            && !std::mem::replace(&mut b.released, true)
        {
            let site = &mut self.sites[b.site as usize];
            site.alive = site.alive.saturating_sub(1);
        }
    }

    /// The buffer at `start` of `len` bytes gets a host copy.
    pub(crate) fn copied(&mut self, start: u64, len: u64) {
        if let Some(b) = self.buffers.get_mut(&(start, len))
            && !std::mem::replace(&mut b.copied, true)
        {
            self.sites[b.site as usize].copied += 1;
        }
    }

    /// The title names `resource`. Whether it is a buffer of the record.
    pub(crate) fn named(&mut self, resource: usize, name: &str) -> bool {
        let Some(b) = self.by_resource.get(&resource).and_then(|key| self.buffers.get_mut(key)) else {
            return false;
        };
        self.named += 1;
        b.name = Some(name.chars().take(NAME).collect::<String>().into_boxed_str());
        true
    }

    /// The copy of `span` (title address, bytes) had `up` bytes sent up and
    /// `fetched` bytes fetched since the last telling.
    pub(crate) fn traffic(&mut self, span: (u64, u64), up: u64, fetched: u64) {
        match self.buffers.get_mut(&span) {
            Some(b) => {
                b.moved[0] += up;
                b.moved[1] += fetched;
                let site = &mut self.sites[b.site as usize];
                site.moved[0] += up;
                site.moved[1] += fetched;
            }
            None => {
                self.unknown[0] += up;
                self.unknown[1] += fetched;
                self.unknown_copies += 1;
            }
        }
    }

    /// For a traffic line: where the buffer of the copy `span` was made.
    pub(crate) fn of(&self, span: (u64, u64), names: &dyn Fn(&[usize]) -> String) -> String {
        let Some(b) = self.buffers.get(&span) else {
            return "no buffer of the record (a window of title memory outside buffers, or a buffer made before the record or put out of it)".to_owned();
        };
        let site = &self.sites[b.site as usize];
        format!(
            "made at site {} ({}) in frame {} by thread {}{}{}{}: {}{}",
            b.site,
            if site.stack == OTHER { "one of the places beyond the record's room".to_owned() } else { names(&site.stack) },
            b.frame,
            b.thread,
            if b.times > 1 { format!(", the {}th at these bytes", b.times) } else { String::new() },
            if b.released { ", released since" } else { "" },
            match &b.name {
                Some(name) => format!(", named {name:?}"),
                None => String::new(),
            },
            b.asked.said(),
            if b.asked.backing == Backing::Placed { format!(", at {:#x} of its heap", b.asked.offset) } else { String::new() },
        )
    }

    /// The lines of the summary since the start: the head, the places by
    /// traffic and then bytes (`most_sites` of them), the buffers by traffic
    /// (`most_buffers`).
    pub(crate) fn summary(&self, most_sites: usize, most_buffers: usize, names: &dyn Fn(&[usize]) -> String) -> Vec<String> {
        let frames = self.frames.max(1.0);
        let mb = |b: u64| b as f64 / 1e6;
        let per = |b: u64| b as f64 / 1e6 / frames;
        let mut out = vec![format!(
            "buffer sites (VICTORY_BUFFER_SITES) since the start, over {:.0} frames of traffic: {} buffers made at {} places ({} in the record, {} put out for room); \
             {} names given by the title; copies without a buffer of the record moved {:.2} MB up and {:.2} MB fetched a frame ({} such copies seen); places by traffic, then bytes:",
            self.frames,
            self.made,
            self.sites.len(),
            self.buffers.len(),
            self.put_out,
            self.named,
            per(self.unknown[0]),
            per(self.unknown[1]),
            self.unknown_copies
        )];
        let mut sites: Vec<(usize, &Site)> = self.sites.iter().enumerate().collect();
        sites.sort_by_key(|(_, s)| std::cmp::Reverse((s.moved[0] + s.moved[1], s.bytes)));
        for (i, s) in sites.into_iter().take(most_sites) {
            let asks: Vec<String> = s.asks.iter().map(|(a, n)| format!("{n} {}", a.said())).collect();
            out.push(format!(
                "  site {i}: {}: {} buffers made ({} alive, {} with a host copy), {:.2} MB ({:#x} to {:#x} bytes each), {:.2} MB up and {:.2} MB fetched a frame; asked as: {}{}",
                if s.stack == OTHER { "the places beyond the record's room".to_owned() } else { names(&s.stack) },
                s.made,
                s.alive,
                s.copied,
                mb(s.bytes),
                s.lens.0.min(s.lens.1),
                s.lens.1,
                per(s.moved[0]),
                per(s.moved[1]),
                asks.join("; "),
                if s.other_asks > 0 { format!("; {} more as others", s.other_asks) } else { String::new() }
            ));
        }
        let mut buffers: Vec<(&(u64, u64), &Created)> = self.buffers.iter().filter(|(_, b)| b.moved != [0; 2]).collect();
        buffers.sort_by_key(|(key, b)| (std::cmp::Reverse(b.moved[0] + b.moved[1]), **key));
        out.push(format!("buffer sites: the {} buffers of the record whose copies moved most, of {} that moved anything:", buffers.len().min(most_buffers), buffers.len()));
        for ((start, len), b) in buffers.into_iter().take(most_buffers) {
            out.push(format!(
                "  {start:#x}+{len:#x}: {:.2} MB up, {:.2} MB fetched a frame; site {}, frame {}, thread {}{}{}; {}{}",
                per(b.moved[0]),
                per(b.moved[1]),
                b.site,
                b.frame,
                b.thread,
                if b.released { ", released" } else { "" },
                match &b.name {
                    Some(name) => format!(", named {name:?}"),
                    None => String::new(),
                },
                b.asked.said(),
                if b.asked.backing == Backing::Placed { format!(", at {:#x} of its heap", b.asked.offset) } else { String::new() },
            ));
        }
        out
    }
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Book) -> T) -> T {
    f(BOOK.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default))
}

/// The title made the buffer `resource` (called under its creation method).
pub(crate) fn created(resource: usize, asked: Asked) {
    if !on() {
        return;
    }
    let stack = crate::callers::outside::<DEPTH>();
    // SAFETY: a plain query.
    let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    with(|book| book.created(resource, asked, stack, thread, crate::frame::current()));
}

/// The title released the buffer `resource`.
pub(crate) fn released(resource: usize) {
    if on() {
        with(|book| book.released(resource));
    }
}

/// The buffer at `start` of `len` bytes gets a host copy.
pub(crate) fn copied(start: u64, len: u64) {
    if on() {
        with(|book| book.copied(start, len));
    }
}

/// The title names the object `this` (`crate::object::set_name`).
pub(crate) fn named(this: usize, name: &str) {
    if !on() {
        return;
    }
    let buffer = with(|book| book.named(this, name));
    // The first names of anything, buffer or not: whether the title names at
    // all, and what its names look like.
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 24 {
        tracing::info!(name, buffer, from = %crate::callers::names(&crate::callers::outside::<3>()), "buffer sites: the title names an object");
    }
}

/// For a traffic line: where the buffer of the copy `span` was made (empty
/// while the record is off).
pub(crate) fn of(span: (u64, u64)) -> String {
    if !on() {
        return String::new();
    }
    format!("; {}", with(|book| book.of(span, &|stack| crate::callers::names(stack))))
}

/// A traffic line was made over `frames` frames from `copies` (span, bytes
/// up, bytes fetched): added to the record, and every [`EVERY`]th time the
/// summary is logged.
pub(crate) fn traffic(frames: f64, copies: impl Iterator<Item = ((u64, u64), u64, u64)>) {
    if !on() {
        return;
    }
    let lines = with(|book| {
        for (span, up, fetched) in copies {
            book.traffic(span, up, fetched);
        }
        book.frames += frames;
        book.lines += 1;
        (book.lines % EVERY == 0).then(|| book.summary(48, 64, &|stack| crate::callers::names(stack)))
    });
    for line in lines.into_iter().flatten() {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(stack: &[usize]) -> String {
        stack.iter().take_while(|&&f| f != 0).map(|f| format!("{f:#x}")).collect::<Vec<_>>().join(" < ")
    }

    fn asked(start: u64, len: u64, flags: u32) -> Asked {
        Asked { start, len, alignment: 0x10000, flags, state: 0, heap_kind: 1, heap_flags: 0, backing: Backing::Committed, offset: 0 }
    }

    const A: [usize; DEPTH] = [0x10, 0x20, 0x30, 0, 0, 0];
    const B: [usize; DEPTH] = [0x10, 0x21, 0x30, 0, 0, 0];

    /// Buffers of two places, one of them with two descriptions: each copy's
    /// traffic is added to its buffer and its place, a release and a name are
    /// kept, a copy no buffer has is counted apart.
    #[test]
    fn traffic_is_summed_by_place_of_creation() {
        let mut book = Book::default();
        book.created(1, asked(0x1000, 0x100, 4), A, 7, 3);
        book.created(2, asked(0x2000, 0x300, 4), A, 7, 3);
        book.created(3, asked(0x3000, 0x200, 0), A, 8, 4);
        book.created(4, asked(0x9000, 0x1000, 4), B, 9, 5);
        assert_eq!(book.sites.len(), 2);
        assert_eq!((book.sites[0].made, book.sites[0].bytes, book.sites[0].lens), (3, 0x600, (0x100, 0x300)));
        assert_eq!(book.sites[0].asks.iter().map(|a| a.1).collect::<Vec<_>>(), [2, 1], "two descriptions at the first place");

        book.copied(0x1000, 0x100);
        book.copied(0x1000, 0x100);
        book.copied(0x9000, 0x1000);
        book.copied(0x5000, 0x100); // not a buffer of the record
        assert_eq!((book.sites[0].copied, book.sites[1].copied), (1, 1));

        assert!(book.named(4, "a name much longer than the record keeps of any name the title gives its buffers"));
        assert!(!book.named(99, "not a buffer"));
        assert_eq!(book.buffers[&(0x9000, 0x1000)].name.as_deref().map(|n| n.chars().count()), Some(NAME));

        book.traffic((0x1000, 0x100), 10, 0);
        book.traffic((0x2000, 0x300), 0, 2_000_000);
        book.traffic((0x9000, 0x1000), 0, 6_000_000);
        book.traffic((0x9000, 0x1000), 0, 6_000_000);
        book.traffic((0x4000_0000, 0x40_0000), 500, 700); // a window
        book.frames = 2.0;
        assert_eq!(book.sites[0].moved, [10, 2_000_000]);
        assert_eq!(book.sites[1].moved, [0, 12_000_000]);
        assert_eq!((book.unknown, book.unknown_copies), ([500, 700], 1));

        book.released(2);
        book.released(2);
        assert_eq!((book.sites[0].alive, book.sites[1].alive), (2, 1));
        // The released one still answers for its traffic.
        assert!(book.of((0x2000, 0x300), &plain).contains("released since"));
        let said = book.of((0x9000, 0x1000), &plain);
        assert!(said.starts_with("made at site 1 (0x10 < 0x21 < 0x30) in frame 5 by thread 9, named"), "{said}");
        assert!(said.ends_with("committed in heap kind 1 flags 0x0, resource flags 0x4, state 0x0, alignment 0x10000"), "{said}");
        assert!(book.of((0x4000_0000, 0x40_0000), &plain).starts_with("no buffer of the record"));

        let lines = book.summary(8, 8, &plain);
        assert!(lines[0].contains("4 buffers made at 2 places (4 in the record, 0 put out for room); 1 names given"), "{}", lines[0]);
        // The place that moved most first: 12 MB fetched over two frames.
        assert!(lines[1].starts_with("  site 1: 0x10 < 0x21 < 0x30: 1 buffers made (1 alive, 1 with a host copy)"), "{}", lines[1]);
        assert!(lines[1].contains("0.00 MB up and 6.00 MB fetched a frame"), "{}", lines[1]);
        assert!(lines[2].starts_with("  site 0: 0x10 < 0x20 < 0x30: 3 buffers made (2 alive, 1 with a host copy)"), "{}", lines[2]);
        assert!(lines[2].contains("0.00 MB up and 1.00 MB fetched a frame"), "{}", lines[2]);
        assert!(lines[2].contains("asked as: 2 committed in heap kind 1 flags 0x0, resource flags 0x4") && lines[2].contains("; 1 committed in heap kind 1 flags 0x0, resource flags 0x0"));
        // Then the buffers that moved, most first; the one without traffic is not among them.
        assert!(lines[3].contains("the 3 buffers of the record whose copies moved most, of 3"));
        assert!(lines[4].starts_with("  0x9000+0x1000: 0.00 MB up, 6.00 MB fetched a frame; site 1, frame 5, thread 9, named"), "{}", lines[4]);
        assert!(lines[5].starts_with("  0x2000+0x300: 0.00 MB up, 1.00 MB fetched a frame; site 0, frame 3, thread 7, released;"), "{}", lines[5]);
        assert_eq!(lines.len(), 7);
    }

    /// A buffer made again at the same bytes stands for the one before; the
    /// old resource's release does not touch it.
    #[test]
    fn a_buffer_made_again_at_the_same_bytes_replaces_the_record() {
        let mut book = Book::default();
        book.created(1, asked(0x1000, 0x100, 4), A, 7, 3);
        book.traffic((0x1000, 0x100), 5, 5);
        book.created(2, asked(0x1000, 0x100, 4), B, 7, 9);
        assert_eq!(book.buffers.len(), 1);
        assert_eq!((book.sites[0].alive, book.sites[1].alive), (0, 1));
        book.released(1);
        let b = &book.buffers[&(0x1000, 0x100)];
        assert_eq!((b.site, b.times, b.released, b.frame), (1, 2, false, 9));
        assert!(book.of((0x1000, 0x100), &plain).contains("the 2th at these bytes"));
        // The place of the first keeps what moved while it was there.
        assert_eq!(book.sites[0].moved, [5, 5]);
    }

    /// The record holds no more than its bounds however many buffers and
    /// places come: released buffers without traffic go first, then the
    /// short ones; the places beyond the room are one.
    #[test]
    fn the_record_is_bounded() {
        let mut book = Book::default();
        // Twice the room, each at a place of its own; the first hundred keep
        // traffic, every third of the rest is released.
        let n = 2 * MOST_BUFFERS as u64;
        for i in 0..n {
            let stack = [0x1000 + i as usize, 0x20, 0, 0, 0, 0];
            book.created(i as usize + 1, asked(i << 20, 0x1000 + i, 0), stack, 1, i);
            if i < 100 {
                book.traffic((i << 20, 0x1000 + i), 1, 1);
            } else if i % 3 == 0 {
                book.released(i as usize + 1);
            }
            assert!(book.buffers.len() <= MOST_BUFFERS && book.by_resource.len() <= book.buffers.len());
            assert!(book.sites.len() <= MOST_SITES && book.by_stack.len() <= MOST_SITES);
        }
        assert_eq!(book.made, n);
        assert_eq!(book.put_out + book.buffers.len() as u64, n);
        assert_eq!(book.sites.len(), MOST_SITES);
        // Everything beyond the room is counted at the one place for it.
        let other = &book.sites[book.by_stack[&OTHER] as usize];
        assert_eq!(other.made, n - (MOST_SITES as u64 - 1));
        assert_eq!(book.sites.iter().map(|s| s.made).sum::<u64>(), n);
        // What moved is still there, and so are the last ones made (the longest).
        assert!((0..100).all(|i| book.buffers.contains_key(&(i << 20, 0x1000 + i))));
        assert!(book.buffers.contains_key(&((n - 1) << 20, 0x1000 + n - 1)));
        // Of the old ones without traffic, the released went before the live.
        let old = |released: bool| book.buffers.values().filter(|b| b.frame >= 100 && b.frame < MOST_BUFFERS as u64 && b.released == released).count();
        assert_eq!(old(true), 0);
        let lines = book.summary(MOST_SITES, 4, &plain);
        assert_eq!(lines.len(), 1 + MOST_SITES + 1 + 4);
        assert!(lines.iter().any(|l| l.contains("the places beyond the record's room")));
    }

    /// The description's words that matter are told apart; lengths and
    /// addresses are not.
    #[test]
    fn descriptions_differ_by_kind_not_by_length() {
        let mut book = Book::default();
        for i in 0..10u64 {
            let mut a = asked(i << 16, 0x100 * (i + 1), (i % 2) as u32 * 4);
            a.backing = Backing::Placed;
            a.offset = i << 16;
            book.created(i as usize + 1, a, A, 1, 0);
        }
        assert_eq!(book.sites[0].asks.len(), 2);
        assert_eq!(book.sites[0].asks.iter().map(|a| a.1).sum::<u64>(), 10);
        assert!(book.of((3 << 16, 0x400), &plain).ends_with("resource flags 0x4, state 0x0, alignment 0x10000, at 0x30000 of its heap"));
        // More kinds than the room for them: counted as others.
        for i in 0..10u32 {
            book.created(100 + i as usize, Asked { state: 0x100 + i, ..asked(0x9_0000_0000 + (u64::from(i) << 16), 0x40, 0) }, A, 1, 0);
        }
        assert_eq!(book.sites[0].asks.len(), MOST_ASKS);
        assert_eq!(book.sites[0].other_asks, 6);
    }
}
