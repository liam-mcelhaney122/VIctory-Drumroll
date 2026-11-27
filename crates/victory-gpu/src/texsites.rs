//! Diagnostics: where the title made each texture the layer reads from title
//! memory, and what the layer reads again and hashes of textures that never
//! change (`VICTORY_TEXTURE_SITES=1`; builds with diagnostics; off unless
//! set).
//!
//! A texture a draw samples is detiled from title memory into a staging
//! buffer, and from then on looked at before every submission that uses it
//! (`Staging::refresh`): one under the write watch is read again when its
//! pages were written, one in view memory is guarded and hashed whole every
//! `VICTORY_TEXTURE_HASH_EVERY` frames (and at every check for its first 64
//! frames), because a write through another view meets no guard. A PC
//! renderer would have uploaded a streamed texture once.
//!
//! What is kept, per texture memory (address and bytes): the place of
//! creation if the title made a resource object for it (the return addresses
//! of its call of the device, [`DEPTH`] of them: the first is the title's
//! texture creation, the next its callers), else "no resource object" (the
//! title wrote the texture's descriptor itself and the layer made the host
//! texture from that); the checks, the bytes hashed, the bytes read after a
//! watched write, and how often the bytes had changed.
//!
//! What is said ([`say`], with the copy-changes windows and at the traffic
//! summaries): per place the textures, their megabytes, megabytes hashed and
//! read again a frame, and how much of that was of textures whose bytes never
//! changed after the layer first read them.

use std::collections::HashMap;
use std::sync::Mutex;

/// Return addresses kept of a creation, outside the runtime.
const DEPTH: usize = 4;
/// Textures and places kept.
const MOST: usize = 65536;
const MOST_SITES: usize = 256;

/// Whether the record is kept.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_TEXTURE_SITES").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::warn!("texture sites (VICTORY_TEXTURE_SITES): every texture the title makes is recorded with the call that made it, and what the layer reads again of it");
        }
        on
    })
}

/// How a texture's bytes were looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// Hashed whole (a guarded texture's turn, or a partly mapped one).
    Hashed,
    /// Read again after a watched write.
    Watched,
    /// The hash, or the read, found other bytes: detiled again.
    Changed,
}

#[derive(Default, Clone)]
struct Texture {
    size: u64,
    /// The place of creation (0: no resource object).
    site: u16,
    /// Times hashed, read after a write, found changed; the bytes of each.
    times: [u64; 3],
    bytes: [u64; 3],
    /// The frame it was first looked at, and last found changed.
    first: u64,
    changed: u64,
}

#[derive(Default)]
struct Site {
    stack: [usize; DEPTH],
    made: u64,
    bytes: u64,
    /// One of its descriptions: width, height, mips, format, flags.
    one: [u32; 5],
}

#[derive(Default)]
pub(crate) struct Book {
    textures: HashMap<usize, Texture>,
    sites: Vec<Site>,
    by_stack: HashMap<[usize; DEPTH], u16>,
    /// By texture memory: the place that made a resource object there.
    made_at: HashMap<usize, u16>,
    dropped: u64,
    /// The frame of the last telling, and the bytes hashed and read again by then.
    told: (u64, [u64; 3]),
}

impl Book {
    fn site(&mut self, stack: [usize; DEPTH]) -> u16 {
        if self.sites.is_empty() {
            // Place 0: no resource object.
            self.sites.push(Site::default());
        }
        if let Some(&i) = self.by_stack.get(&stack) {
            return i;
        }
        if self.sites.len() >= MOST_SITES {
            return 0;
        }
        let i = self.sites.len() as u16;
        self.sites.push(Site { stack, ..Site::default() });
        self.by_stack.insert(stack, i);
        i
    }

    /// The title made a texture resource at `memory` from `stack`.
    pub(crate) fn created(&mut self, memory: usize, bytes: u64, one: [u32; 5], stack: [usize; DEPTH]) {
        let i = self.site(stack);
        let site = &mut self.sites[i as usize];
        site.made += 1;
        site.bytes += bytes;
        site.one = one;
        if self.made_at.len() < MOST || self.made_at.contains_key(&memory) {
            self.made_at.insert(memory, i);
        }
        // (A texture read at that memory before was another.)
        self.textures.remove(&memory);
    }

    /// `size` bytes of the texture at `memory` were looked at in `frame`.
    pub(crate) fn read(&mut self, memory: usize, size: u64, how: Read, frame: u64) {
        if !self.textures.contains_key(&memory) && self.textures.len() >= MOST {
            self.dropped += 1;
            return;
        }
        let site = self.made_at.get(&memory).copied().unwrap_or(0);
        if self.sites.is_empty() {
            self.sites.push(Site::default());
        }
        let t = self.textures.entry(memory).or_insert_with(|| Texture { size, site, first: frame, ..Texture::default() });
        if t.size != size {
            // Another texture at that memory.
            *t = Texture { size, site, first: frame, ..Texture::default() };
        }
        // The first filling is no change: the first hash's "changed", and
        // the first read under the write watch.
        let first = t.times[2] == 0 && t.times[0] + t.times[1] <= usize::from(how == Read::Changed) as u64;
        if how == Read::Changed && first {
            return;
        }
        let i = how as usize;
        t.times[i] += 1;
        t.bytes[i] += size;
        // (Under the write watch a texture is read again only when written.)
        if how == Read::Watched && !first {
            t.times[2] += 1;
            t.bytes[2] += size;
        }
        if how != Read::Hashed && !first {
            t.changed = frame;
        }
    }

    /// The lines: the head, then the places by bytes looked at.
    pub(crate) fn lines(&mut self, frame: u64, names: &dyn Fn(&[usize]) -> String) -> Vec<String> {
        let frames = frame.saturating_sub(self.told.0).max(1) as f64;
        let mb = |b: u64| b as f64 / 1048576.0;
        #[derive(Default, Clone, Copy)]
        struct Sum {
            textures: u64,
            bytes: u64,
            looked: [u64; 3],
            quiet: u64,
            quiet_bytes: u64,
            quiet_looked: u64,
        }
        let mut sums = vec![Sum::default(); self.sites.len().max(1)];
        let mut all = [0u64; 3];
        for t in self.textures.values() {
            let s = &mut sums[(t.site as usize).min(self.sites.len().saturating_sub(1))];
            s.textures += 1;
            s.bytes += t.size;
            for i in 0..3 {
                s.looked[i] += t.bytes[i];
                all[i] += t.bytes[i];
            }
            if t.times[2] == 0 {
                s.quiet += 1;
                s.quiet_bytes += t.size;
                s.quiet_looked += t.bytes[0] + t.bytes[1];
            }
        }
        let since = [0, 1, 2].map(|i| all[i].saturating_sub(self.told.1[i]));
        let total: Sum = sums.iter().fold(Sum::default(), |mut a, s| {
            a.textures += s.textures;
            a.bytes += s.bytes;
            a.quiet += s.quiet;
            a.quiet_bytes += s.quiet_bytes;
            a.quiet_looked += s.quiet_looked;
            a
        });
        let mut out = vec![format!(
            "texture sites (VICTORY_TEXTURE_SITES): {} textures of {:.0} MB were looked at again since they were first read ({} not kept for room); since the last telling, per \
             frame over {frames:.0} frames: {:.2} MB hashed, {:.2} MB read after a watched write, {:.2} MB found changed; {} of the textures ({:.0} MB) never changed after \
             their first reading, and {:.0} MB of all that was hashed or read again since the start was theirs ({:.0} MB was of textures that did change); by place of creation:",
            total.textures,
            mb(total.bytes),
            self.dropped,
            mb(since[0]) / frames,
            mb(since[1]) / frames,
            mb(since[2]) / frames,
            total.quiet,
            mb(total.quiet_bytes),
            mb(total.quiet_looked),
            mb((all[0] + all[1]).saturating_sub(total.quiet_looked)),
        )];
        self.told = (frame, all);
        let mut order: Vec<usize> = (0..sums.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse((sums[i].looked[0] + sums[i].looked[1], self.sites.get(i).map_or(0, |s| s.bytes))));
        for i in order.into_iter().take(24) {
            let (s, site) = (&sums[i], self.sites.get(i));
            let made = site.map_or((0, 0, [0; 5]), |s| (s.made, s.bytes, s.one));
            out.push(format!(
                "  {}: {} resources made ({:.0} MB; one of {}x{}, {} levels, format {}, flags {:#x}); {} textures of {:.0} MB looked at again: {:.0} MB hashed, {:.0} MB read after \
                 a write, {:.0} MB found changed since the start; {} of them ({:.0} MB) never changed, {:.0} MB of the looking was theirs",
                if i == 0 { "no resource object (a descriptor the title wrote itself)".to_owned() } else { site.map_or(String::new(), |s| names(&s.stack)) },
                made.0,
                mb(made.1),
                made.2[0],
                made.2[1],
                made.2[2],
                made.2[3],
                made.2[4],
                s.textures,
                mb(s.bytes),
                mb(s.looked[0]),
                mb(s.looked[1]),
                mb(s.looked[2]),
                s.quiet,
                mb(s.quiet_bytes),
                mb(s.quiet_looked),
            ));
        }
        out
    }
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Book) -> T) -> T {
    f(BOOK.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default))
}

/// The title made a texture resource at `memory` (called under its creation
/// method): `one` is its width, height, levels, format and flags.
pub(crate) fn created(memory: usize, bytes: u64, one: [u32; 5]) {
    if !on() {
        return;
    }
    let stack = crate::callers::outside::<DEPTH>();
    with(|book| book.created(memory, bytes, one, stack));
}

/// `size` bytes of the texture at `memory` were looked at.
pub(crate) fn read(memory: usize, size: usize, how: Read) {
    if !on() {
        return;
    }
    let frame = crate::frame::current();
    with(|book| book.read(memory, size as u64, how, frame));
}

/// The lines, logged.
pub(crate) fn say() {
    if !on() {
        return;
    }
    let frame = crate::frame::current();
    for line in with(|book| book.lines(frame, &|stack| crate::callers::names(stack))) {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(stack: &[usize]) -> String {
        stack.iter().take_while(|&&f| f != 0).map(|f| format!("{f:#x}")).collect::<Vec<_>>().join(" < ")
    }

    /// A texture's first filling is no change; what is hashed and read again
    /// is summed by its place of creation, and a texture that never changed
    /// is told apart from one that did.
    #[test]
    fn looking_is_summed_by_place_and_quiet_textures_told_apart() {
        let mut book = Book::default();
        book.created(0x1000, 1 << 20, [1024, 1024, 11, 71, 0], [0x10, 0x20, 0, 0]);
        // A resource's texture: filled (a change that is none), then hashed three times, unchanged.
        book.read(0x1000, 1 << 20, Read::Hashed, 5);
        book.read(0x1000, 1 << 20, Read::Changed, 5);
        for frame in [40, 72, 104] {
            book.read(0x1000, 1 << 20, Read::Hashed, frame);
        }
        // One the title made no resource for: hashed, changed once later.
        book.read(0x9000, 2 << 20, Read::Hashed, 6);
        book.read(0x9000, 2 << 20, Read::Changed, 6);
        book.read(0x9000, 2 << 20, Read::Hashed, 38);
        book.read(0x9000, 2 << 20, Read::Changed, 38);
        assert_eq!(book.textures[&0x1000].times, [4, 0, 0]);
        assert_eq!((book.textures[&0x9000].times, book.textures[&0x9000].changed), ([2, 0, 1], 38));
        let lines = book.lines(105, &plain);
        assert!(lines[0].starts_with("texture sites (VICTORY_TEXTURE_SITES): 2 textures of 3 MB"), "{}", lines[0]);
        assert!(lines[0].contains("1 of the textures (1 MB) never changed after their first reading, and 4 MB of all"), "{}", lines[0]);
        assert!(lines[0].contains("(4 MB was of textures that did change)"), "{}", lines[0]);
        // The place with most looked at first; the two by their names.
        assert!(lines.iter().any(|l| l.contains("0x10 < 0x20: 1 resources made (1 MB; one of 1024x1024, 11 levels, format 71")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("no resource object") && l.contains("1 textures of 2 MB looked at again")), "{lines:?}");
        // A resource made anew at a texture's memory: what was known of the old one goes.
        book.created(0x1000, 1 << 20, [512, 512, 10, 71, 0], [0x10, 0x20, 0, 0]);
        assert!(!book.textures.contains_key(&0x1000));
        // Another size at the same memory is another texture.
        book.read(0x9000, 1 << 20, Read::Hashed, 200);
        assert_eq!(book.textures[&0x9000].times, [1, 0, 0]);
    }
}
