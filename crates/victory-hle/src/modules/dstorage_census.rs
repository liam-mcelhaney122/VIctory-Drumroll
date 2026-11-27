//! The offline bench of the streaming census (`re_notes/storage.md`): the
//! requests of a run's streaming log (`VICTORY_DSTORAGE_LOG`) done again
//! from the title's files, read in place and held in memory only; nothing of
//! them is written anywhere, only counts, times and hashes are printed.
//!
//! ```text
//! VICTORY_CENSUS_LOG=<dstorage.log> VICTORY_CENSUS_GAME=<game folder>
//! [VICTORY_CENSUS_THREADS=1] [VICTORY_CENSUS_EVERY=1] [VICTORY_CENSUS_PASSES=1]
//! cargo test --profile diag -p victory-hle --lib census_bench -- --ignored --nocapture
//! ```
//!
//! Each distinct file range (file, offset, sizes, options) is done once per
//! pass; `EVERY` keeps one range in so many. Per codec it reports the
//! read (from the file cache after the first pass), the inflate, the BCPack
//! unpack by the decoder in use and by the new one (and whether their bytes
//! agree), and what a store of unpacked data would cost to read back: an
//! LZ4 decode of the unpacked bytes and a plain copy of them.

use super::*;
use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;
use std::os::windows::fs::FileExt;

#[derive(Clone)]
struct Wanted {
    file: usize,
    offset: u64,
    source: usize,
    destination: usize,
    options: u64,
}

#[derive(Default, Clone, Copy)]
struct Sums {
    requests: u64,
    packed: u64,
    mid: u64,
    out: u64,
    read: u64,
    inflate: u64,
    lanes: u64,
    blocks: u64,
    bcpack_new: u64,
    lz4_bytes: u64,
    lz4: u64,
    copy: u64,
    compared: u64,
    differed: u64,
    failed: u64,
}

impl Sums {
    fn add(&mut self, o: &Sums) {
        macro_rules! add {
            ($($f:ident),*) => { $(self.$f += o.$f;)* };
        }
        add!(requests, packed, mid, out, read, inflate, lanes, blocks, bcpack_new, lz4_bytes, lz4, copy, compared, differed, failed);
    }
}

fn codec(options: u64) -> String {
    let bc = (options & BCPACK) >> 1;
    match (options & ZLIB != 0, bc) {
        (true, 0) => "zlib".into(),
        (false, 0) => "none".into(),
        (true, bc) => format!("zlib+BC{bc}"),
        (false, bc) => format!("BC{bc}"),
    }
}

fn wanted(log: &str, game: &std::path::Path) -> (Vec<std::fs::File>, Vec<Wanted>, u64) {
    let reader = std::io::BufReader::new(std::fs::File::open(log).expect("the log"));
    let mut by_address: HashMap<String, usize> = HashMap::new();
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut all = 0;
    for line in reader.lines() {
        let line = line.expect("a line");
        let p: Vec<&str> = line.split('\t').collect();
        match p[0] {
            "F" if p.len() >= 3 => {
                let path = p[2].split_once(":\\").map_or(p[2], |(_, rest)| rest);
                let host = game.join(path);
                match std::fs::File::open(&host) {
                    Ok(file) => {
                        by_address.insert(p[1].to_string(), files.len());
                        files.push(file);
                    }
                    Err(error) => println!("not opened: {} ({error})", host.display()),
                }
            }
            "R" if p.len() >= 13 => {
                let options = u64::from_str_radix(p[7], 16).expect("options");
                let only_bcpack = std::env::var_os("VICTORY_CENSUS_BCPACK").is_some();
                if options & MEMORY_SOURCE != 0 || p[12] != "0" || (only_bcpack && options & BCPACK == 0) {
                    continue;
                }
                all += 1;
                let Some(&file) = by_address.get(p[3]) else {
                    continue;
                };
                let w = Wanted {
                    file,
                    offset: p[4].parse().expect("offset"),
                    source: p[5].parse().expect("source"),
                    destination: p[6].parse().expect("destination"),
                    options: options & !PAGE_DESTINATION,
                };
                if seen.insert((w.file, w.offset, w.source, w.destination, w.options)) {
                    out.push(w);
                }
            }
            _ => {}
        }
    }
    (files, out, all)
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn one(files: &[std::fs::File], w: &Wanted, tables: &Tables, bufs: &mut [Vec<u8>; 5], check: bool) -> Sums {
    let ns = |t: std::time::Instant| t.elapsed().as_nanos() as u64;
    let mut s = Sums { requests: 1, packed: w.source as u64, out: w.destination as u64, ..Sums::default() };
    let [source, mid, out, other, lz] = bufs;
    source.resize(w.source, 0);
    let t = std::time::Instant::now();
    let mut done = 0;
    while done < w.source {
        match files[w.file].seek_read(&mut source[done..], w.offset + done as u64) {
            Ok(0) | Err(_) => {
                s.failed += 1;
                return s;
            }
            Ok(n) => done += n,
        }
    }
    s.read = ns(t);
    let bc = ((w.options & BCPACK) >> 1) as u8;
    let packed: &[u8] = if w.options & ZLIB != 0 {
        let size = if bc != 0 { w.destination * 2 + (1 << 16) } else { w.destination };
        mid.resize(size, 0);
        let t = std::time::Instant::now();
        let Ok(n) = inflate_with(Inflater::Libdeflate, source, mid) else {
            s.failed += 1;
            return s;
        };
        s.inflate = ns(t);
        s.mid = n as u64;
        &mid[..n]
    } else {
        source
    };
    out.resize(w.destination, 0);
    if bc != 0 {
        match bcpack::decode_timed(bc, packed, out, tables) {
            Ok([l, b]) => {
                s.lanes = l;
                s.blocks = b;
            }
            Err(_) => {
                s.failed += 1;
                return s;
            }
        }
        other.resize(w.destination, 0);
        let t = std::time::Instant::now();
        let new = bcpack::decode_fast(bc, packed, other, tables);
        s.bcpack_new = ns(t);
        if check {
            s.compared = 1;
            s.differed = u64::from(new.is_err() || fnv(out) != fnv(other) || out != other);
        }
    } else if w.options & ZLIB == 0 {
        let n = w.destination.min(w.source);
        out[..n].copy_from_slice(&source[..n]);
    } else {
        out[..s.mid as usize].copy_from_slice(packed);
    }
    // What a store of unpacked data would read back: LZ4 and a plain copy.
    lz.clear();
    other.resize(w.destination, 0);
    let packed_lz = lz4_flex::block::compress(out);
    s.lz4_bytes = packed_lz.len() as u64;
    let t = std::time::Instant::now();
    let n = lz4_flex::block::decompress_into(&packed_lz, other).unwrap_or(0);
    s.lz4 = ns(t);
    assert_eq!(n, out.len(), "LZ4 round trip");
    let t = std::time::Instant::now();
    other.copy_from_slice(out);
    std::hint::black_box(&other);
    s.copy = ns(t);
    s
}

#[test]
#[ignore = "needs a streaming log and the title's files"]
fn census_bench() {
    let log = std::env::var("VICTORY_CENSUS_LOG").expect("VICTORY_CENSUS_LOG");
    let game = std::path::PathBuf::from(std::env::var("VICTORY_CENSUS_GAME").expect("VICTORY_CENSUS_GAME"));
    let number = |name: &str, default: usize| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
    let threads = number("VICTORY_CENSUS_THREADS", 1).max(1);
    let every = number("VICTORY_CENSUS_EVERY", 1).max(1);
    let passes = number("VICTORY_CENSUS_PASSES", 1).max(1);
    let (files, wanted, all) = wanted(&log, &game);
    let wanted: Vec<Wanted> = wanted.into_iter().step_by(every).collect();
    println!("{all} file requests in the log, {} distinct ranges kept (one in {every}), {threads} threads, {passes} passes", wanted.len());
    let tables = Tables::builtin().expect("tables");
    {
        // The rate of the counter the streaming log's cycles come from, on a busy loop.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
            fn GetCurrentThread() -> *mut std::ffi::c_void;
        }
        let cycles = || {
            let mut c = 0;
            // SAFETY: this thread's pseudo handle and a place for the count.
            unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
            c
        };
        let (c0, t0) = (cycles(), std::time::Instant::now());
        let mut x = 1u64;
        while t0.elapsed().as_millis() < 300 {
            for _ in 0..10_000 {
                x = std::hint::black_box(x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1));
            }
        }
        println!("thread cycle counter: {:.3} cycles a ns on a busy loop", (cycles() - c0) as f64 / t0.elapsed().as_nanos() as f64);
    }
    for pass in 0..passes {
        let next = AtomicUsize::new(0);
        let started = std::time::Instant::now();
        let sums: Vec<BTreeMap<String, Sums>> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    scope.spawn(|| {
                        let mut bufs: [Vec<u8>; 5] = Default::default();
                        let mut sums: BTreeMap<String, Sums> = BTreeMap::new();
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            let Some(w) = wanted.get(i) else {
                                break;
                            };
                            let s = one(&files, w, &tables, &mut bufs, true);
                            sums.entry(codec(w.options)).or_default().add(&s);
                        }
                        sums
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().expect("a worker")).collect()
        });
        let wall = started.elapsed().as_secs_f64();
        let mut by: BTreeMap<String, Sums> = BTreeMap::new();
        for m in sums {
            for (k, v) in m {
                by.entry(k).or_default().add(&v);
            }
        }
        let mut total = Sums::default();
        println!("\npass {pass}: {wall:.1} s wall");
        println!(
            "{:>10} {:>8} {:>9} {:>9} {:>9} | MB/s of output per thread: {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} | {:>6} {:>8} {:>6}",
            "codec", "requests", "packed MB", "mid MB", "out MB", "read", "inflate", "bcpack", "lanes%", "new", "lz4", "copy", "lz4 %", "compared", "differ"
        );
        for (k, s) in by.iter().chain(std::iter::once((&"all".to_string(), &{
            for s in by.values() {
                total.add(s);
            }
            total
        }))) {
            let rate = |ns: u64, bytes: u64| if ns == 0 { 0.0 } else { bytes as f64 / (ns as f64 / 1e9) / 1e6 };
            let bcpack = s.lanes + s.blocks;
            println!(
                "{k:>10} {:>8} {:>9.1} {:>9.1} {:>9.1} |                              {:>7.0} {:>7.0} {:>7.1} {:>7.0} {:>7.0} {:>7.0} {:>7.0} | {:>6.1} {:>8} {:>6}{}",
                s.requests,
                s.packed as f64 / 1e6,
                s.mid as f64 / 1e6,
                s.out as f64 / 1e6,
                rate(s.read, s.out),
                rate(s.inflate, if k.contains("BC") { s.mid } else { s.out }),
                rate(bcpack, s.out),
                if bcpack == 0 { 0.0 } else { 100.0 * s.lanes as f64 / bcpack as f64 },
                rate(s.bcpack_new, s.out),
                rate(s.lz4, s.out),
                rate(s.copy, s.out),
                if s.out == 0 { 0.0 } else { 100.0 * s.lz4_bytes as f64 / s.out as f64 },
                s.compared,
                s.differed,
                if s.failed > 0 { format!(" ({} failed)", s.failed) } else { String::new() }
            );
            println!(
                "{:>10} ms in all: read {:.0}, inflate {:.0}, bcpack {:.0} (lanes {:.0}, blocks {:.0}), new bcpack {:.0}, lz4 {:.0}, copy {:.0}",
                "",
                s.read as f64 / 1e6,
                s.inflate as f64 / 1e6,
                bcpack as f64 / 1e6,
                s.lanes as f64 / 1e6,
                s.blocks as f64 / 1e6,
                s.bcpack_new as f64 / 1e6,
                s.lz4 as f64 / 1e6,
                s.copy as f64 / 1e6
            );
        }
    }
}

use std::sync::atomic::AtomicUsize;
