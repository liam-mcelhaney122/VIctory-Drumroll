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
    ("""    with(|table| {
        table.over(at, at.saturating_add(len)).iter().any(|start| {
            table.by_start.get(start).is_some_and(|e| {
                e.seen.load(Relaxed) & SEEN_LOCKED != 0 || matches!(e.class(), Class::ReadBack | Class::Dynamic)
            })
        })
    })
    .unwrap_or(false)
}""", """    with(|table| table.locked_over(at, len)).unwrap_or(false)
}

impl Table {
    /// [`locked_over`] of this table.
    fn locked_over(&self, at: u64, len: u64) -> bool {
        self.over(at, at.saturating_add(len)).iter().any(|start| {
            self.by_start
                .get(start)
                .is_some_and(|e| e.seen.load(Relaxed) & SEEN_LOCKED != 0 || matches!(e.class(), Class::ReadBack | Class::Dynamic))
        })
    }
}"""),
    ("""    /// Off (the default): nothing is kept and nothing is answered.
    #[test]
    fn off_by_default() {""", """    /// A buffer the title locked, or one classed read back, keeps a copy over
    /// it off card-only (`VICTORY_LAND_AT_LOCK`); others do not.
    #[test]
    fn locked_buffers_are_found_over_a_range() {
        let mut t = Table::default();
        let made = Made { path: 0x1234, place: 0x5678, usage: 0x8, flags: 0, init: 0, table: 0 };
        t.insert(0x10_0000, 0x1000, 1, made, None, 0);
        t.insert(0x10_2000, 0x1000, 2, Made { place: 0x9999, ..made }, None, 0);
        assert!(!t.locked_over(0x10_0000, 0x4000));
        t.by_start[&0x10_2000].seen.fetch_or(SEEN_LOCKED, Relaxed);
        assert!(t.locked_over(0x10_0000, 0x4000));
        assert!(!t.locked_over(0x10_0000, 0x1000), "the other buffer only");
        t.by_start[&0x10_0000].class.store(Class::ReadBack as u8, Relaxed);
        assert!(t.locked_over(0x10_0800, 0x10));
    }

    /// Off (the default): nothing is kept and nothing is answered.
    #[test]
    fn off_by_default() {"""),
])

edit("crates/victory-gpu/src/ownres.rs", [
    ("""        if let Some((by, seen)) = LOCKED.lock().unwrap_or_else(|e| e.into_inner()).take() {""",
     """        if crate::cardonly::land_at_lock() {
            tracing::info!(
                "own resources: copies kept off card-only for a buffer the title locks (VICTORY_LAND_AT_LOCK) {:.1} a frame",
                per(crate::cardonly::KEPT_FOR_LOCK.swap(0, Relaxed))
            );
        }
        if let Some((by, seen)) = LOCKED.lock().unwrap_or_else(|e| e.into_inner()).take() {"""),
])
print("ok")
