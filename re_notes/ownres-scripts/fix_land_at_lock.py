import sys
root = sys.argv[1]


def edit(path, pairs):
    p = root + "/" + path
    s = open(p, encoding="utf-8").read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old[:90], s.count(old))
        s = s.replace(old, new)
    open(p, "w", encoding="utf-8", newline="\n").write(s)


edit("crates/victory-gpu/src/port_classes.rs", [
    ("""/// The class of the buffer that holds `at`, if the table has one there.""",
     """/// Whether a buffer object the title ever locked (its own lock, which its
/// read-back lock `+0x524dab0` goes through), or one classed read back or
/// dynamic, lies in `[at, at + len)` (the card's address) (`crate::cardonly`,
/// `VICTORY_LAND_AT_LOCK`). False without the table.
pub(crate) fn locked_over(at: u64, len: u64) -> bool {
    if !ANY.load(Relaxed) {
        return false;
    }
    with(|table| {
        table.over(at, at.saturating_add(len)).iter().any(|start| {
            table.by_start.get(start).is_some_and(|e| {
                e.seen.load(Relaxed) & SEEN_LOCKED != 0 || matches!(e.class(), Class::ReadBack | Class::Dynamic)
            })
        })
    })
    .unwrap_or(false)
}

/// The class of the buffer that holds `at`, if the table has one there."""),
])

edit("crates/victory-gpu/src/cardonly.rs", [
    ("""pub(crate) fn wanted(copy: &Shadow, mode: &Mode, after: u32) -> bool {""",
     """/// `VICTORY_LAND_AT_LOCK=1` (with `VICTORY_CARD_ONLY=auto`; off by
/// default): what shaders write is landed only for the title's read-back
/// buffers, read at its lock. A copy in the card's memory becomes card-only
/// after one frame of shader writes and no bytes of the CPU's sent up (not
/// 30), unless it holds a buffer the title locks (`port_classes::locked_over`:
/// its read-back buffers go through its lock, `+0x524dab0` > `+0x5121690`,
/// and read the records stamped two frames before, so the relay's landing
/// ahead of the lock costs the title no wait). The tripwire stays the net: a
/// touch of anything else brings the card's bytes back first
/// (`re_notes/ownres.md` 11.3 K4).
pub(crate) fn land_at_lock() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_LAND_AT_LOCK").is_ok_and(|v| v.trim() == "1"))
}

/// Since the last line: copies kept off card-only by [`land_at_lock`] for a
/// buffer the title locks.
pub(crate) static KEPT_FOR_LOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn wanted(copy: &Shadow, mode: &Mode, after: u32) -> bool {"""),
    ("""        Mode::Auto => {
            if !declared || sent {
                only.streak.store(0, Relaxed);
                return false;
            }
            only.streak.fetch_add(1, Relaxed) + 1 >= after
        }""",
     """        Mode::Auto => {
            if !declared || sent {
                only.streak.store(0, Relaxed);
                return false;
            }
            if land_at_lock() {
                let (start, len) = copy.span();
                if crate::port_classes::locked_over(start, len) {
                    only.streak.store(0, Relaxed);
                    KEPT_FOR_LOCK.fetch_add(1, Relaxed);
                    return false;
                }
                return true;
            }
            only.streak.fetch_add(1, Relaxed) + 1 >= after
        }"""),
])
print("ok")
