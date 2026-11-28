import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()


def rep(old, new, count=1):
    global s
    assert s.count(old) == count, (old[:90], s.count(old))
    s = s.replace(old, new)


rep("""pub(super) fn stage() -> u32 {""", """/// The title's buffer copies on the card whether flights are in the air or
/// not (`VICTORY_CARD_COPIES=1`, with `VICTORY_CARD_STEPS=2`; off by
/// default): every copy of a submission goes through [`plan`] as if flights
/// read or wrote its bytes. Done on the card between the host copies of its
/// source and destination, title memory is not copied in on the CPU, nor
/// watched and refreshed again for it: what the copy wrote is the card's
/// shader write, compared and landed by the relay like any other
/// (`re_notes/ownres.md` 11.3 K2). A submission [`plan`] refuses goes the old
/// way, counted by why.
pub(super) fn card_copies() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| stage() >= 2 && std::env::var("VICTORY_CARD_COPIES").is_ok_and(|v| v.trim() == "1"))
}

/// The proof of [`card_copies`] (`VICTORY_CARD_COPIES_CHECK=1`, builds with
/// diagnostics): for a copy taken only because of the switch, a digest of
/// its source's title bytes at the submission (what the CPU's copy would have
/// put), compared with the destination's title bytes once the relay landed
/// the card's (`Taken::landed`); counted by where the destination lies.
#[cfg(feature = "diagnostics")]
fn card_copies_check() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| card_copies() && std::env::var("VICTORY_CARD_COPIES_CHECK").is_ok_and(|v| v.trim() == "1"))
}

/// Since the last line: copies taken only by [`card_copies`]; of those
/// checked: alike, differing, unreadable; by region of the destination
/// (below 4 GiB, the tiled heap, the general heaps, above).
pub(crate) static WIDENED: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];
#[cfg(feature = "diagnostics")]
pub(crate) static CHECKED: [[std::sync::atomic::AtomicU64; 3]; 4] = [const { [const { std::sync::atomic::AtomicU64::new(0) }; 3] }; 4];

/// The region a title address lies in, for the counts.
fn region(at: usize) -> usize {
    match at as u64 {
        a if a < 1 << 32 => 0,
        a if a < 0x9_0000_0000 => 1,
        a if a < 0xa_0000_0000 => 2,
        _ => 3,
    }
}

/// A digest of title memory `[at, at + len)`, if it can be read.
#[cfg(feature = "diagnostics")]
fn title_digest(at: usize, len: usize) -> Option<u128> {
    let mut bytes = vec![0u8; len];
    crate::host::read_into(at as *const u8, &mut bytes).then(|| crate::texture::digest(&bytes).0)
}

pub(super) fn stage() -> u32 {""")

# card_steps(): go on without flights when the switch asks and a copy is there.
rep("""        let (written, copies) = {
            let line = line();
            if line.written.is_empty() {
                return None;
            }
            (line.written.clone(), copies(&line))
        };
        let looked = crate::timeline::span("steps on the card: whether in the way");
        blocked_by(&written, runs, false)?;""", """        let widen = card_copies() && runs.iter().any(|l| l.deferred().copies.iter().any(|s| matches!(s, Step::Copy(..))));
        let (written, copies) = {
            let line = line();
            if line.written.is_empty() && !widen {
                return None;
            }
            (line.written.clone(), copies(&line))
        };
        let looked = crate::timeline::span("steps on the card: whether in the way");
        if blocked_by(&written, runs, false).is_none() && !widen {
            return None;
        }""")

# does_of: every copy asked with the switch; remember which were only for it.
rep("""                &Step::Copy(dst, src, len) => Does::Copy {
                    dst,
                    src,
                    len,
                    asked: copy_blocked(written, dst, src, len).is_some(),
                },""", """                &Step::Copy(dst, src, len) => Does::Copy {
                    dst,
                    src,
                    len,
                    asked: copy_blocked(written, dst, src, len).is_some() || card_copies(),
                },""")

# Taken: the checks.
rep("""pub(super) struct Taken {
    own: Own,""", """pub(super) struct Taken {
    /// [`card_copies_check`]: (destination, bytes, the source's digest at the
    /// submission) of copies taken only by the switch.
    #[cfg(feature = "diagnostics")]
    check: Vec<(usize, usize, u128)>,
    own: Own,""")
rep("""    /// The submission has run and landed: the list and its buffer are free.
    pub(super) fn landed(self) {""", """    /// The submission has run and landed: the list and its buffer are free.
    pub(super) fn landed(self) {
        #[cfg(feature = "diagnostics")]
        for &(dst, len, before) in &self.check {
            let row = &CHECKED[region(dst)];
            match title_digest(dst, len) {
                Some(now) if now == before => row[0].fetch_add(1, Ordering::Relaxed),
                Some(_) => row[1].fetch_add(1, Ordering::Relaxed),
                None => row[2].fetch_add(1, Ordering::Relaxed),
            };
        }""")
rep("""        Ok(Some(Taken {
            own,
            steps: chosen.iter().map(|&(i, _)| steps[i]).collect(),
            copied,
        }))""", """        // Copies taken only by the switch: counted, and checked if asked.
        #[cfg(feature = "diagnostics")]
        let mut check = Vec::new();
        if card_copies() {
            for &(i, _) in &chosen {
                if let Does::Copy { dst, src, len, .. } = does[i]
                    && copy_blocked(written, dst, src, len).is_none()
                {
                    WIDENED[region(dst)].fetch_add(1, Ordering::Relaxed);
                    #[cfg(feature = "diagnostics")]
                    if card_copies_check()
                        && let Some(d) = title_digest(src, len)
                    {
                        check.push((dst, len, d));
                    }
                    let _ = (dst, src, len);
                }
            }
        }
        Ok(Some(Taken {
            #[cfg(feature = "diagnostics")]
            check,
            own,
            steps: chosen.iter().map(|&(i, _)| steps[i]).collect(),
            copied,
        }))""")

# Tests.
rep("""    use super::*;""", """    use super::*;

    #[test]
    fn regions_of_destinations() {
        assert_eq!(region(0x3f40_0000), 0);
        assert_eq!(region(0x5_0000_1000), 1);
        assert_eq!(region(0x9_6000_0000), 2);
        assert_eq!(region(0xa_1000_0000), 3);
    }

    /// With the switch, a copy no flight blocks goes through the plan as a
    /// blocked one does: taken, its destination written.
    #[test]
    fn a_copy_no_flight_blocks_can_be_planned() {
        let does = vec![Does::Copy { dst: 0x9_0000_1000, src: 0x9_0000_0000, len: 0x100, asked: true }];
        let chosen = plan(&does, 2, false, &mut None).unwrap();
        assert_eq!(chosen.iter().map(|c| c.0).collect::<Vec<_>>(), vec![0]);
        // Stage 1 does no copies.
        assert!(plan(&does, 1, false, &mut None).is_err());
        // A copy onto itself is refused.
        let onto = vec![Does::Copy { dst: 0x9_0000_0080, src: 0x9_0000_0000, len: 0x100, asked: true }];
        assert!(plan(&onto, 2, false, &mut None).is_err());
    }""", 1)
open(p, "w", encoding="utf-8", newline="\n").write(s)
print("ok")
