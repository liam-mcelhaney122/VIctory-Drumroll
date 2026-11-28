import sys
root = sys.argv[1]


def edit(path, pairs):
    p = root + "/" + path
    s = open(p, encoding="utf-8").read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old[:90], s.count(old))
        s = s.replace(old, new)
    open(p, "w", encoding="utf-8", newline="\n").write(s)


# The one change in shadow.rs: the size a copy is made with.
if False: edit("crates/victory-gpu/src/shadow.rs", [
    ("""        let size = len.next_multiple_of(1 << 16);""",
     """        let size = crate::ownres::copy_size(key.1, len);"""),
])

edit("crates/victory-gpu/src/ownres.rs", [
    # --- the switch and the size --------------------------------------------
    ("""/// The keys units are registered under:""", """/// `VICTORY_OWN_RESOURCES_SMALL=1` (with `VICTORY_OWN_RESOURCES_COPIES=1`):
/// every card-part unit gets a copy of its own whatever its size, rounded to
/// 4 KiB, not 64 KiB (`re_notes/ownres.md` 12.3 step 2).
fn small_copies() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_OWN_RESOURCES_SMALL").is_ok_and(|v| v.trim() == "1"))
}

/// The bytes of the host copy `shadow::lookup` makes for title buffer `key`
/// of `len` bytes: rounded up to 64 KiB as for every buffer, so that views
/// ending in the buffer's last 256 bytes fit; a unit's own copy with
/// [`small_copies`] to 4 KiB beyond those 256 bytes.
pub(crate) fn copy_size(key: usize, len: u64) -> u64 {
    copy_size_of(key & UNIT_KEY == UNIT_KEY && small_copies(), len)
}

/// [`copy_size`] with the choice made.
fn copy_size_of(small: bool, len: u64) -> u64 {
    if small { (len + 256).next_multiple_of(4096) } else { len.next_multiple_of(1 << 16) }
}

/// The keys units are registered under:"""),
    ("""        copies: own_copies(),
        copies_min: copies_min(),""", """        copies: own_copies(),
        copies_min: if small_copies() { 0 } else { copies_min() },"""),

    # --- processor parts kept as units of their own kind -------------------
    ("""    /// with the bytes final).
    Brought = 3,
}""", """    /// with the bytes final).
    Brought = 3,
    /// A loaded resource's processor part (objects, vtables, counts): kept
    /// to say where a range meets it; never final, never answered for.
    Processor = 4,
}"""),
    ("""    let fills: Vec<(u64, u64)> = physical.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (card(at), len)).collect();
    let mut life = life_mut();
    for &(start, len) in &fills {
        life.fill(start, len, Kind::Chunk, 0);
    }""", """    let fills: Vec<(u64, u64)> = physical.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (card(at), len)).collect();
    let processor: Vec<(u64, u64)> = virtual_part.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (card(at), len)).collect();
    let mut life = life_mut();
    for &(start, len) in &processor {
        life.fill(start, len, Kind::Processor, 0);
    }
    for &(start, len) in &fills {
        life.fill(start, len, Kind::Chunk, 0);
    }"""),
    # chunks given back: the processor part too.
    ("""    let Some((_, physical)) = map_chunks(map) else {
        return;
    };
    count(N_FREED, physical.len() as u64);
    let starts: Vec<(u64, u64)> = physical.iter().filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (to_card(at), len)).collect();""",
     """    let Some((virtual_part, physical)) = map_chunks(map) else {
        return;
    };
    count(N_FREED, physical.len() as u64);
    let starts: Vec<(u64, u64)> =
        physical.iter().chain(&virtual_part).filter(|c| plausible(c.0, c.1)).map(|&(at, len)| (to_card(at), len)).collect();"""),
    ("""                State::Final if u.inflight == 0 => match u.kind {
                    Kind::Chunk => Lies::Done,
                    Kind::Buffer | Kind::Texture => Lies::Made,
                    Kind::Brought => Lies::Brought,
                },""", """                _ if u.kind == Kind::Processor => Lies::Heap,
                State::Final if u.inflight == 0 => match u.kind {
                    Kind::Chunk => Lies::Done,
                    Kind::Buffer | Kind::Texture => Lies::Made,
                    Kind::Brought => Lies::Brought,
                    Kind::Processor => Lies::Heap,
                },"""),
    ("""["chunk", "buffer with bytes", "texture with bytes", "R5"][*k as usize]""",
     """["chunk", "buffer with bytes", "texture with bytes", "R5", "processor part"][*k as usize]"""),
    ("""    static TRIPS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];""",
     """    static TRIPS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];"""),
    ("""        TRIPS[4].store(armed.len() as u64, Relaxed);
    }

    /// The proof is off""",
     """        TRIPS[5].store(armed.len() as u64, Relaxed);
    }

    /// The proof is off"""),
    ("""        TRIPS[4].store(0, Relaxed);
    }""", """        TRIPS[5].store(0, Relaxed);
    }"""),
    ("""        let trips = [TRIPS[0].swap(0, Relaxed), TRIPS[1].swap(0, Relaxed), TRIPS[2].swap(0, Relaxed), TRIPS[3].swap(0, Relaxed), TRIPS[4].load(Relaxed)];""",
     """        let trips = [TRIPS[0].swap(0, Relaxed), TRIPS[1].swap(0, Relaxed), TRIPS[2].swap(0, Relaxed), TRIPS[3].swap(0, Relaxed), TRIPS[5].load(Relaxed)];"""),

    # --- why an answer is no -----------------------------------------------
    ("""    /// The generation of `[from, to)` if every byte of it is owned: the""", """    /// Why `[from, to)` is not answered for ([`Refusal`]).
    pub(crate) fn why_not(&self, from: u64, to: u64) -> Refusal {
        let Some((&s, u)) = self.units.range(..=from).next_back().filter(|(s, u)| from - **s < u.len) else {
            return if self.over(from, to).iter().any(|s| self.units[s].kind == Kind::Processor) { Refusal::Processor } else { Refusal::NoUnit };
        };
        if u.kind == Kind::Processor || self.over(from, to).iter().any(|s| self.units[s].kind == Kind::Processor) {
            return Refusal::Processor;
        }
        if self.refused & (1 << u.kind as u8) != 0 {
            return Refusal::Kind;
        }
        if !u.owned() || u.hot_until > self.now.load(Relaxed) {
            return Refusal::NotFinal;
        }
        if s + u.len < to {
            return Refusal::LeavesUnit;
        }
        Refusal::Other
    }

    /// The generation of `[from, to)` if every byte of it is owned: the"""),
    ("""/// What the bytes found differing at an address lie in (the census).""", """/// Why a refresh's range is not answered for by the units ([`Life::why_not`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Refusal {
    /// It begins in no unit, and meets no processor part.
    NoUnit = 0,
    /// It begins in a unit and reaches past its end (into memory of no unit,
    /// or of a unit that is not the next one after it).
    LeavesUnit = 1,
    /// The unit is not final now (filling, being written, locked, ending,
    /// or held out after a write told).
    NotFinal = 2,
    /// It meets a loaded resource's processor part.
    Processor = 3,
    /// The unit's kind is not answered for (`VICTORY_OWN_RESOURCES_NOT`).
    Kind = 4,
    /// None of these (several units with a gap, more than the most looked at).
    Other = 5,
}

const REFUSALS: usize = 6;
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const REFUSAL_NAMES: [&str; REFUSALS] = ["no unit", "leaves its unit", "unit not final", "meets a processor part", "kind not answered", "other"];
/// Since the line: answers given (held, taken) by copies of units' own and by
/// other copies; refusals by reason.
static ANSWERED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static REFUSED: [AtomicU64; REFUSALS] = [const { AtomicU64::new(0) }; REFUSALS];

/// What the bytes found differing at an address lie in (the census)."""),
    ("""    let own = with(|life| {
        life.now.store(crate::frame::current(), Relaxed);
        life.answer(id as u32, (window.0 as u64, window.1 as u64), address as u64, address.saturating_add(len) as u64)
    })
    .unwrap_or(Own::No);""", """    let (from, to) = (address as u64, address.saturating_add(len) as u64);
    let (own, why, unit_copy) = with(|life| {
        life.now.store(crate::frame::current(), Relaxed);
        let own = life.answer(id as u32, (window.0 as u64, window.1 as u64), from, to);
        let why = (own == Own::No).then(|| life.why_not(from, to));
        // A unit's own copy holds exactly its unit (`flush`): one that starts there.
        let unit_copy = life.units.get(&(window.0 as u64)).is_some_and(|u| u.registered);
        (own, why, unit_copy)
    })
    .unwrap_or((Own::No, Some(Refusal::NoUnit), false));
    match (&own, why) {
        (Own::Held, _) => ANSWERED[if unit_copy { 0 } else { 2 }].fetch_add(1, Relaxed),
        (Own::Take(_), _) => ANSWERED[if unit_copy { 1 } else { 3 }].fetch_add(1, Relaxed),
        (Own::No, Some(why)) => REFUSED[why as usize].fetch_add(1, Relaxed),
        (Own::No, None) => 0,
    };"""),
    ("""        if crate::cardonly::land_at_lock() {""", """        {
            let a: Vec<u64> = ANSWERED.iter().map(|n| n.swap(0, Relaxed)).collect();
            let r: Vec<u64> = REFUSED.iter().map(|n| n.swap(0, Relaxed)).collect();
            if a.iter().chain(&r).any(|&n| n != 0) {
                let refusals = REFUSAL_NAMES.iter().zip(&r).map(|(n, &c)| format!("{n} {:.1}", per(c))).collect::<Vec<_>>().join(", ");
                tracing::info!(
                    "own resources answers a frame: from units' own copies held {:.1}, taken {:.1}; from other copies held {:.1}, taken {:.1}; refused: {refusals}",
                    per(a[0]),
                    per(a[1]),
                    per(a[2]),
                    per(a[3])
                );
            }
        }
        if crate::cardonly::land_at_lock() {"""),

    # --- tests ---------------------------------------------------------------
    ("""    #[test]
    fn the_switch_reads_off_census_and_on() {""", """    /// Copies are made on 64 KiB, a unit's own with the small switch on 4 KiB
    /// beyond 256 bytes of room.
    #[test]
    fn copy_sizes() {
        assert_eq!(copy_size_of(false, 0x1000), 0x1_0000);
        assert_eq!(copy_size_of(false, 0x1_0001), 0x2_0000);
        assert_eq!(copy_size_of(true, 0x1000), 0x2000, "256 bytes of room past the end");
        assert_eq!(copy_size_of(true, 0xe00), 0x1000);
        assert_eq!(copy_size_of(true, 0x2_3000), 0x2_4000);
        // Not a unit's key: as every buffer, whatever the switch.
        assert_eq!(copy_size(0x1234, 0x1000), 0x1_0000);
    }

    /// Why a range is not answered for, each reason once.
    #[test]
    fn refusals_by_reason() {
        let mut l = life();
        let a = BASE + 0x90_0000;
        assert_eq!(l.why_not(a, a + 0x10), Refusal::NoUnit);
        l.fill(a, 0x1000, Kind::Chunk, 0);
        assert_eq!(l.why_not(a, a + 0x10), Refusal::NotFinal);
        l.finish(a, 0x1000, 1);
        assert_eq!(l.why_not(a + 0xf00, a + 0x1100), Refusal::LeavesUnit);
        l.fill(a + 0x1000, 0x1000, Kind::Processor, 0);
        assert_eq!(l.why_not(a + 0xf00, a + 0x1100), Refusal::Processor);
        assert_eq!(l.why_not(a + 0x1100, a + 0x1200), Refusal::Processor);
        assert_eq!(l.answer(1, (0, u64::MAX), a + 0x1100, a + 0x1200), Own::No, "a processor part is never answered");
        l.own(a + 0x3000, 0x100, Kind::Brought, 9, 1);
        l.refused = 1 << Kind::Brought as u8;
        assert_eq!(l.why_not(a + 0x3000, a + 0x3010), Refusal::Kind);
        l.refused = 0;
        l.now.store(5, Relaxed);
        l.told(a, a + 0x10, 2);
        assert_eq!(l.why_not(a, a + 0x10), Refusal::NotFinal, "held out after a told write");
    }

    #[test]
    fn the_switch_reads_off_census_and_on() {"""),
])
print("ok")
