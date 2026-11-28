import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
old = """pub(super) fn card_copies() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| stage() >= 2 && std::env::var("VICTORY_CARD_COPIES").is_ok_and(|v| v.trim() == "1"))
}"""
new = """pub(super) fn card_copies() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if stage() < 2 {
        return false;
    }
    // It can change while the title runs (`VICTORY_AB`): a phase without it
    // leaves the copies to the CPU, as before.
    #[cfg(feature = "diagnostics")]
    {
        static BIT: OnceLock<Option<u32>> = OnceLock::new();
        if let Some(bit) = *BIT.get_or_init(|| crate::ab::bit("VICTORY_CARD_COPIES")) {
            return crate::ab::on(bit);
        }
    }
    *ON.get_or_init(|| std::env::var("VICTORY_CARD_COPIES").is_ok_and(|v| v.trim() == "1"))
}"""
assert s.count(old) == 1
s = s.replace(old, new)
old2 = """fn card_copies_check() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| card_copies() && std::env::var("VICTORY_CARD_COPIES_CHECK").is_ok_and(|v| v.trim() == "1"))
}"""
new2 = """fn card_copies_check() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    card_copies() && *ON.get_or_init(|| std::env::var("VICTORY_CARD_COPIES_CHECK").is_ok_and(|v| v.trim() == "1"))
}"""
assert s.count(old2) == 1
s = s.replace(old2, new2)
open(p, "w", encoding="utf-8", newline="\n").write(s)
print("ok")
