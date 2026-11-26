//! The buffer port's table (`VICTORY_PORT_BUFFERS=1`, read in `victory-gpu`'s
//! `port_buffers`): the places in the title's code that make its buffers,
//! and what each makes.
//!
//! On the console every buffer is memory the CPU and the card both see, so
//! its Direct3D is never told whether the title will read a buffer back. The
//! title's own code knows: the code that makes the buffer a compute pass
//! writes is other code, or passes other arguments, than the code that makes
//! one the CPU fills. A row here names such a place by the return address of
//! a call on the way to the device's creation method (an offset in the
//! image), with the bytes of the code around it, and says what the buffers
//! made through it are for ([`Kind`]).
//!
//! Nothing of the title is changed: the rows are only compared ([`check`]).
//! A row whose bytes are not the image's is left out and said so (another
//! build of the title), and the layer then treats buffers made there as it
//! treats every buffer it knows nothing of.
//!
//! How the rows were found: `VICTORY_BUFFER_SITES=1` (`victory-gpu`'s
//! `bufsites`) records the call stack of every buffer the title makes and
//! sums the bus traffic of the copies per place; the functions around the
//! return addresses were then read in the image (`tools/title/dis.py`). What
//! was read, derived and assumed for each row is in its `evidence`.

/// What a buffer is for, as far as the code that makes it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Not known: treated as every buffer was before.
    Unknown = 0,
    /// Shaders write it and the title's CPU never reads it: its bytes can
    /// stay on the card.
    ShadersOnly = 1,
    /// The title's CPU writes it and shaders only read it: nothing a shader
    /// is declared to write there needs to come back.
    CpuWrites = 2,
    /// Both sides write it, or the CPU reads what shaders wrote: as before.
    Both = 3,
}

/// A place in the title that makes buffers of one kind.
#[derive(Clone, Copy, Debug)]
pub struct Site {
    /// The image offset a creation made through this place returns to: the
    /// instruction after a call on the way to the device's method.
    pub returns: usize,
    /// The bytes compared: where they start in the image, and what they are.
    /// They hold the call that returns to `returns`.
    pub window: usize,
    pub bytes: &'static [u8],
    /// The buffer's bytes if the place makes others too (0: any length).
    pub len: u64,
    pub kind: Kind,
    /// What is made here, in a few words, and what the kind rests on.
    pub what: &'static str,
    pub evidence: &'static str,
}

/// What became of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The image's bytes are the row's: it is used.
    Same,
    /// They are not: left out (another build of the title).
    Differs,
    /// The row does not lie in the image, or its return address does not
    /// follow a byte of its window: left out.
    Outside,
}

/// Compares `sites` with `image` (the mapped image's bytes from its base).
pub fn check_in(image: &[u8], sites: &[Site]) -> Vec<Checked> {
    sites
        .iter()
        .map(|site| {
            let Some(end) = site.window.checked_add(site.bytes.len()) else {
                return Checked::Outside;
            };
            // The call that returns to `returns` ends inside the window.
            if site.bytes.is_empty() || end > image.len() || site.returns <= site.window || site.returns > end {
                return Checked::Outside;
            }
            if image[site.window..end] == *site.bytes { Checked::Same } else { Checked::Differs }
        })
        .collect()
}

/// Compares `sites` with the image of `size` bytes mapped at `base`, says
/// what became of each, and returns the rows that are the image's.
///
/// # Safety
/// The image is mapped at `base` for `size` bytes, readable.
pub unsafe fn check(base: usize, size: usize, sites: &[Site]) -> Vec<Site> {
    // SAFETY: the caller's mapped image.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let checked = check_in(image, sites);
    let mut same = Vec::new();
    for (site, checked) in sites.iter().zip(checked) {
        let at = format_args!("{:#x}", site.returns);
        match checked {
            Checked::Same => {
                tracing::info!(returns = %at, kind = ?site.kind, len = site.len, what = site.what, "buffer port: a place of the title that makes buffers is as expected (VICTORY_PORT_BUFFERS)");
                same.push(*site);
            }
            Checked::Differs => {
                tracing::warn!(returns = %at, what = site.what, "buffer port: left out, the title's bytes there are not the ones expected (another build?)")
            }
            Checked::Outside => tracing::warn!(returns = %at, what = site.what, "buffer port: left out, the place does not lie in the image"),
        }
    }
    same
}

/// The places of game_scarlett_master.exe 1.0.2.1 (image offsets).
pub const SITES: &[Site] = &[];

#[cfg(test)]
mod tests {
    use super::*;

    fn site(returns: usize, window: usize, bytes: &'static [u8]) -> Site {
        Site { returns, window, bytes, len: 0, kind: Kind::ShadersOnly, what: "a test's", evidence: "none" }
    }

    /// A row is used only if the image holds its bytes where it says; one
    /// byte off, a row past the image's end or one whose return address is
    /// not in its window is left out.
    #[test]
    fn a_site_whose_bytes_differ_is_refused() {
        let mut image = vec![0x90u8; 0x200];
        // `call qword ptr [rax+0x428]` at 0x100, returning to 0x106.
        image[0x100..0x106].copy_from_slice(&[0xff, 0x90, 0x28, 0x04, 0x00, 0x00]);
        const CALL: &[u8] = &[0xff, 0x90, 0x28, 0x04, 0x00, 0x00];
        let rows = [
            site(0x106, 0x100, CALL),
            // The same bytes expected one byte further on: not there.
            site(0x107, 0x101, CALL),
            // Another build: one byte of the displacement differs.
            site(0x106, 0x100, &[0xff, 0x90, 0x30, 0x04, 0x00, 0x00]),
            // Past the end of the image.
            site(0x206, 0x1fd, CALL),
            // The return address is not just after a byte of the window.
            site(0x120, 0x100, CALL),
            site(0x100, 0x100, CALL),
            site(0x106, 0x100, &[]),
            site(usize::MAX, usize::MAX - 2, CALL),
        ];
        assert_eq!(
            check_in(&image, &rows),
            [Checked::Same, Checked::Differs, Checked::Differs, Checked::Outside, Checked::Outside, Checked::Outside, Checked::Outside, Checked::Outside]
        );
        // SAFETY: the test's own bytes.
        let same = unsafe { check(image.as_ptr() as usize, image.len(), &rows) };
        assert_eq!(same.len(), 1);
        assert_eq!((same[0].returns, same[0].kind), (0x106, Kind::ShadersOnly));
        // The image changed under a row that was the same: refused now.
        image[0x103] ^= 1;
        assert_eq!(check_in(&image, &rows[..1]), [Checked::Differs]);
    }

    /// Every row of the table is well formed: its return address follows a
    /// byte of its window, it says what it makes and why, and no two rows
    /// name the same return address and length.
    #[test]
    fn the_table_is_well_formed() {
        for (i, s) in SITES.iter().enumerate() {
            assert!(!s.bytes.is_empty() && s.returns > s.window && s.returns <= s.window + s.bytes.len(), "{:#x}", s.returns);
            assert!(!s.what.is_empty() && !s.evidence.is_empty(), "{:#x}", s.returns);
            assert!(SITES[..i].iter().all(|o| (o.returns, o.len) != (s.returns, s.len)), "{:#x} twice", s.returns);
        }
    }
}
