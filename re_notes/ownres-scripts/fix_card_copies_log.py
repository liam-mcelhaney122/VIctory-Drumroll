import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
old = """    let r: Vec<f64> = RECORDED.iter().map(|r| r.swap(0, Ordering::Relaxed) as f64 / frames).collect();
    tracing::info!(
        "steps on the card, per frame: {:.0} copy commands recorded;"""
new = """    if card_copies() {
        let w: Vec<f64> = WIDENED.iter().map(|n| n.swap(0, Ordering::Relaxed) as f64 / frames).collect();
        tracing::info!(
            "title copies on the card that no flight blocked (VICTORY_CARD_COPIES=1), per frame, by destination: {:.1} below 4 GiB, \\
             {:.1} the tiled heap, {:.1} the general heaps, {:.1} above",
            w[0],
            w[1],
            w[2],
            w[3]
        );
        #[cfg(feature = "diagnostics")]
        if card_copies_check() {
            let c: Vec<Vec<u64>> = CHECKED.iter().map(|row| row.iter().map(|n| n.swap(0, Ordering::Relaxed)).collect()).collect();
            tracing::warn!(
                "title copies on the card checked (VICTORY_CARD_COPIES_CHECK=1), since the line, alike/differing/unreadable by \\
                 destination: below 4 GiB {:?}, the tiled heap {:?}, the general heaps {:?}, above {:?}",
                c[0],
                c[1],
                c[2],
                c[3]
            );
        }
    }
    let r: Vec<f64> = RECORDED.iter().map(|r| r.swap(0, Ordering::Relaxed) as f64 / frames).collect();
    tracing::info!(
        "steps on the card, per frame: {:.0} copy commands recorded;"""
assert s.count(old) == 1
s = s.replace(old, new)
open(p, "w", encoding="utf-8", newline="\n").write(s)
print("ok")
