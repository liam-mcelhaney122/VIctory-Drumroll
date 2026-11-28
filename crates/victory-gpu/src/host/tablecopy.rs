//! The title's copy into a buffer of ours that stands for a title buffer by itself
//! (`crate::consttable`: the title's constants tables over card memory of ours), done on the
//! card at its place in the list.
//!
//! Unlike [`place`]'s copies there is no title memory beside the buffer to keep level: the
//! buffer is the title's buffer, what the card puts there is all there is, and the views of it
//! are bound in it. So nothing is done at the submission but, for a source in ordinary title
//! memory, the fill of the list's upload memory the card copies out of.

use super::*;

impl HostList {
    /// Copies `len` bytes into `to` at `at` at this place of the list: out of `from` (a buffer
    /// the card has the bytes in already, and the offset there), or, without one, out of upload
    /// memory of the list that takes the title memory at `src` when the list is submitted.
    /// What is recorded ahead is done first and what follows sees the bytes (the two waits, as
    /// [`HostList::place_copy`] has them). False: nothing was recorded.
    ///
    /// The caller's: `to` and `from` stay alive while the list may run, and the ranges lie in
    /// them.
    pub(crate) fn table_copy(&self, to: &ID3D12Resource, at: u64, from: Option<(&ID3D12Resource, u64)>, src: usize, len: usize) -> bool {
        if len == 0 {
            return false;
        }
        let Some(host) = host() else {
            return false;
        };
        let scratch;
        let (from, offset) = match from {
            Some(from) => from,
            None => {
                let Some((buffer, offset, data)) = self.scratch_at(len as u64) else {
                    return false;
                };
                self.defer_fill(data, src as *const u8, len);
                scratch = buffer;
                (&scratch, offset)
            }
        };
        // SAFETY: an open list; live buffers (the list keeps its upload memory, the others are
        // the caller's), ranges inside them.
        unsafe {
            place::wait_for_all(host, &self.list);
            self.list.CopyBufferRegion(to, at, from, offset, len as u64);
            place::wait_for_all(host, &self.list);
        }
        #[cfg(feature = "diagnostics")]
        self.note_op(|| format!("copy of {len:#x} bytes into a buffer of ours at {at:#x}, on the card (the title's constants table)"));
        self.changed_something();
        true
    }
}
