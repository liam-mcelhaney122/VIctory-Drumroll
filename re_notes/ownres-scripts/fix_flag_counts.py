import sys
root = sys.argv[1]


def edit(path, pairs):
    p = root + "/" + path
    s = open(p, encoding="utf-8").read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old[:90], s.count(old))
        s = s.replace(old, new)
    open(p, "w", encoding="utf-8", newline="\n").write(s)


edit("crates/victory-loader/src/write_sites.rs", [
    ("""fn or_byte(code: &[u8]) -> Option<(usize, u8, u8, &[u8], u8)> {""",
     """pub(crate) fn or_byte(code: &[u8]) -> Option<(usize, u8, u8, &[u8], u8)> {"""),
])

edit("crates/victory-loader/src/port_writes.rs", [
    ("""/// The code at `to` for the store `store` at `at`: the store as it was while the byte at
/// `enabled` is 0, else the store only if it would change its byte; then back behind it.
fn stub(store: &[u8], at: usize, to: usize, enabled: usize) -> Option<Vec<u8>> {""",
     """/// What counts the look of a store (`counts` not 0): `[counts]` += 1 (reached), and
/// `[counts + 8]` += 1 when every bit it sets is set already (the store is left out). The flags
/// and every register come out as they went in (`pushfq` ... `popfq`).
fn count_look(store: &[u8], counts: usize) -> Option<Vec<u8>> {
    let (_, rex, modrm, rest, constant) = crate::write_sites::or_byte(store)?;
    let mut out = vec![0x9c, 0x50, 0x51]; // pushfq ; push rax ; push rcx
    // movzx eax, byte [m] (the store's own address: its base register is not the stack)
    if rex & 0x43 != 0 {
        out.push(rex & 0x43);
    }
    out.extend([0x0f, 0xb6, modrm & 0xc7]);
    out.extend(rest);
    out.extend([0x48, 0xb9]); // mov rcx, counts
    out.extend((counts as u64).to_le_bytes());
    out.extend([0xf0, 0x48, 0xff, 0x01]); // lock inc qword [rcx]
    out.extend([0x24, constant]); // and al, constant
    out.extend([0x3c, constant]); // cmp al, constant
    out.extend([0x75, 0x05]); // jne past the next
    out.extend([0xf0, 0x48, 0xff, 0x41, 0x08]); // lock inc qword [rcx+8]
    out.extend([0x59, 0x58, 0x9d]); // pop rcx ; pop rax ; popfq
    Some(out)
}

/// The code at `to` for the store `store` at `at`: the store as it was while the byte at
/// `enabled` is 0, else the store only if it would change its byte; then back behind it. With
/// `counts` (not 0), the look counts itself ([`count_look`]).
fn stub(store: &[u8], at: usize, to: usize, enabled: usize, counts: usize) -> Option<Vec<u8>> {"""),
    ("""    out.extend([0x75, u8::try_from(store.len() + 5).ok()?]); // jne the look
    out.extend(store);
    out.extend(crate::console_insn::jump(to + out.len(), at + store.len())?);
    let (len, look) = crate::write_sites::or_stub(store, at, to + out.len())?;""",
     """    out.extend([0x75, u8::try_from(store.len() + 5).ok()?]); // jne the look
    out.extend(store);
    out.extend(crate::console_insn::jump(to + out.len(), at + store.len())?);
    if counts != 0 {
        out.extend(count_look(store, counts)?);
    }
    let (len, look) = crate::write_sites::or_stub(store, at, to + out.len())?;"""),
    ("""/// Changes `sites` in the image of `size` bytes at `base`; their code reads the byte at
/// `enabled`. What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet; `enabled` stays valid for as long as
/// the image runs.
pub unsafe fn apply(base: usize, size: usize, enabled: usize, sites: &[Site]) -> Vec<Hooked> {""",
     """/// Changes `sites` in the image of `size` bytes at `base`; their code reads the byte at
/// `enabled`. With `counts` (not 0: two `u64` a site, in the sites' order), each look counts
/// itself and the stores it leaves out. What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet; `enabled` and `counts` stay valid
/// for as long as the image runs.
pub unsafe fn apply(base: usize, size: usize, enabled: usize, counts: usize, sites: &[Site]) -> Vec<Hooked> {"""),
    ("""    for site in sites {
        let done = (|| {""",
     """    for (i, site) in sites.iter().enumerate() {
        let counts = if counts == 0 { 0 } else { counts + 16 * i };
        let done = (|| {"""),
    ("""            let (Some(body), Some(jump)) = (stub(site.bytes, at, to, enabled), crate::console_insn::jump(at, to)) else {""",
     """            let (Some(body), Some(jump)) = (stub(site.bytes, at, to, enabled, counts), crate::console_insn::jump(at, to)) else {"""),
    ("""                assert_eq!(apply(place, 0x10000, enabled as usize, &mine), [Hooked::Done]);""",
     """                let counts = Box::leak(Box::new([0u64; 2]));
                assert_eq!(apply(place, 0x10000, enabled as usize, counts.as_mut_ptr() as usize, &mine), [Hooked::Done]);"""),
    ("""                // An object on a page of its own, its flag set, the page read-only: with the""",
     """                // The looks counted: 256 values with the switch on, and those of them with
                // every bit set already left out.
                let set = (0..=255u8).filter(|v| v & bits == bits).count() as u64;
                assert_eq!(counts[0], 256, "{site:?}");
                assert_eq!(counts[1], set);
                // An object on a page of its own, its flag set, the page read-only: with the"""),
])

edit("apps/victory/src/run.rs", [
    ("""        let done = unsafe { apply(image.base(), size, victory_hle::port_writes::cell_address(), &SITES) };""",
     """        let done = unsafe { apply(image.base(), size, victory_hle::port_writes::cell_address(), victory_hle::port_writes::counts_address(), &SITES) };"""),
])

edit("crates/victory-gpu/src/port_writes.rs", [
    ("""pub fn cell_address() -> usize {""",
     """/// The flag stores' looks, two `u64` a site (reached; left out, the bits set already), written
/// by the stubs (`victory_loader::port_writes::apply`).
pub static FLAG_COUNTS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

/// Where [`FLAG_COUNTS`] is, for the launcher.
pub fn counts_address() -> usize {
    FLAG_COUNTS.as_ptr() as usize
}

/// The flag stores' looks since the last asking: (reached, left out) a site.
pub(crate) fn flag_counts() -> [(u64, u64); 5] {
    std::array::from_fn(|i| (FLAG_COUNTS[2 * i].swap(0, Relaxed), FLAG_COUNTS[2 * i + 1].swap(0, Relaxed)))
}

pub fn cell_address() -> usize {"""),
])

edit("crates/victory-gpu/src/ownres.rs", [
    ("""        if crate::cardonly::land_at_lock() {""",
     """        {
            let looks = crate::port_writes::flag_counts();
            if looks.iter().any(|&(n, _)| n != 0) {
                let names = ["+0x4e9d2ae", "+0x4e9d821", "+0x4e9d84f", "+0x4e9d87d", "+0x4e9d8aa"];
                let text = names
                    .iter()
                    .zip(&looks)
                    .map(|(n, &(r, s))| format!("{n} {:.1} looked, {:.1} left out", per(r), per(s)))
                    .collect::<Vec<_>>()
                    .join("; ");
                tracing::info!("the title's flag stores a frame (VICTORY_PORT_WRITES_FLAGS): {text}");
            }
        }
        if crate::cardonly::land_at_lock() {"""),
])
print("ok")
