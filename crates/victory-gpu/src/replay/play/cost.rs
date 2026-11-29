//! What recording the frame's host lists costs the processor, and nothing else
//! (`VICTORY_REPLAY_RECORD_COST=<rounds>[,<threads>]`, off by default; stage C's
//! prototype measurement, `re_notes/hostlists.md`).
//!
//! The capture holds the host calls our layer made for one frame, with every
//! object already resolved. Recording them again on fresh lists, without
//! sending anything to the card, is the price of the host calls themselves: what
//! a call on the title's recording thread would cost if it had nothing to
//! convert. The replay's own per-list preparation (`translate`: its sets of
//! pipelines, the table roots, merged copies, timestamps) is left out; the
//! lookups of objects by id in hash maps stay in, so the figure is an upper
//! bound of a form that keeps host objects in our own structures.
//!
//! Four figures, each the median of the rounds: one thread recording every list;
//! the same lists spread over `threads` threads (each list on one thread, with
//! its own allocator, as the title's five recording threads would hold them);
//! lists opened and closed with nothing in them (the per-list part); and, in one
//! more round with a clock read around every call, the time by kind of call (the
//! clock's own cost measured on an empty pair and taken off).

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::Result;
use windows::Win32::Graphics::Direct3D12::*;

use super::{Player, Report};
use crate::replay::wire::Cmd;

/// `(rounds, threads)` when asked for.
pub(super) fn asked() -> Option<(u32, usize)> {
    let v = std::env::var("VICTORY_REPLAY_RECORD_COST").ok()?;
    let mut it = v.split(',');
    let rounds = it.next()?.trim().parse::<u32>().ok()?.clamp(1, 1000);
    let threads = it.next().and_then(|t| t.trim().parse::<usize>().ok()).unwrap_or(5).clamp(1, 32);
    Some((rounds, threads))
}

/// The player shared with the recording threads.
struct Shared<'a>(&'a Player);
// SAFETY: the threads only call `Player::command`, which reads the player's maps
// and calls methods of the D3D12 objects in them (free-threaded); nothing of the
// player is written while they run.
unsafe impl Sync for Shared<'_> {}

fn kind(c: &Cmd) -> &'static str {
    match c {
        Cmd::Draw { .. } => "Draw",
        Cmd::DrawIndexed { .. } => "DrawIndexed",
        Cmd::Dispatch { .. } => "Dispatch",
        Cmd::DispatchMesh { .. } => "DispatchMesh",
        Cmd::CopyBuffer { .. } => "CopyBuffer",
        Cmd::CopyTexture { .. } => "CopyTexture",
        Cmd::CopyResource { .. } => "CopyResource",
        Cmd::Resolve { .. } => "Resolve",
        Cmd::ResolveRegion { .. } => "ResolveRegion",
        Cmd::Topology { .. } => "Topology",
        Cmd::Viewports { .. } => "Viewports",
        Cmd::Scissors { .. } => "Scissors",
        Cmd::BlendFactor { .. } => "BlendFactor",
        Cmd::StencilRef { .. } => "StencilRef",
        Cmd::Pipeline { .. } => "Pipeline",
        Cmd::Barriers { .. } => "Barriers",
        Cmd::Heaps { .. } => "Heaps",
        Cmd::RootSignature { .. } => "RootSignature",
        Cmd::Table { .. } => "Table",
        Cmd::Constants { .. } => "Constants",
        Cmd::RootView { .. } => "RootView",
        Cmd::IndexBuffer { .. } => "IndexBuffer",
        Cmd::VertexBuffers { .. } => "VertexBuffers",
        Cmd::Targets { .. } => "Targets",
        Cmd::ClearDepth { .. } => "ClearDepth",
        Cmd::ClearTarget { .. } => "ClearTarget",
        Cmd::Discard { .. } => "Discard",
        Cmd::BeginQuery { .. } => "BeginQuery",
        Cmd::EndQuery { .. } => "EndQuery",
        Cmd::ResolveQuery { .. } => "ResolveQuery",
        Cmd::Indirect { .. } => "Indirect",
        Cmd::WriteImmediate { .. } => "WriteImmediate",
        Cmd::DepthBounds { .. } => "DepthBounds",
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

type Pair = (ID3D12CommandAllocator, ID3D12GraphicsCommandList);

impl Player {
    fn pair(&self) -> Result<Pair> {
        let (allocator, list) = self.plain_list()?;
        // SAFETY: an open list made just now.
        unsafe { list.Close()? };
        Ok((allocator, list))
    }

    /// Records `lists` (submission index, commands) onto `pairs` once; the time in microseconds.
    fn record_once(&self, lists: &[(usize, &[Cmd])], pairs: &[Pair], empty: bool) -> Result<f64> {
        let began = Instant::now();
        for ((submit, cmds), (allocator, list)) in lists.iter().zip(pairs) {
            let version = self.version_of.get(*submit).copied().unwrap_or(0);
            // SAFETY: the pair was never sent; the list is closed.
            unsafe {
                allocator.Reset()?;
                list.Reset(allocator, None)?;
                if !empty {
                    for c in *cmds {
                        self.command(list, c, version);
                    }
                }
                list.Close()?;
            }
        }
        Ok(began.elapsed().as_secs_f64() * 1e6)
    }

    /// The figures, as lines; nothing goes to the card.
    pub(super) fn record_cost(&mut self, o: &super::Options, rounds: u32, threads: usize) -> Result<Vec<String>> {
        let mut report = Report::default();
        let submits = self.edited(o, &mut report, &[]);
        let lists: Vec<(usize, &[Cmd])> = submits
            .iter()
            .enumerate()
            .flat_map(|(i, s)| s.iter().map(move |l| (i, l.as_slice())))
            .collect();
        let calls: usize = lists.iter().map(|l| l.1.len()).sum();
        let mut by_kind: BTreeMap<&str, (u64, f64)> = BTreeMap::new();
        for c in lists.iter().flat_map(|l| l.1) {
            by_kind.entry(kind(c)).or_default().0 += 1;
        }
        let mut out = vec![format!(
            "record cost: {} submissions, {} lists, {} host calls; {} rounds, {} threads",
            submits.len(),
            lists.len(),
            calls,
            rounds,
            threads
        )];

        // One thread.
        let pairs: Vec<Pair> = lists.iter().map(|_| self.pair()).collect::<Result<_>>()?;
        self.record_once(&lists, &pairs, false)?; // warm: the allocators grow once
        let mut one = Vec::new();
        let mut empty = Vec::new();
        for _ in 0..rounds {
            one.push(self.record_once(&lists, &pairs, false)?);
            empty.push(self.record_once(&lists, &pairs, true)?);
        }
        let one = median(one);
        let empty = median(empty);
        out.push(format!(
            "one thread: {:.2} ms a frame, {:.0} ns a call (with the lists' own open and close); lists opened and closed empty: {:.2} ms, {:.1} us a list",
            one / 1000.0,
            one * 1000.0 / calls.max(1) as f64,
            empty / 1000.0,
            empty / lists.len().max(1) as f64
        ));
        out.push(format!(
            "one thread, calls alone: {:.0} ns a call",
            (one - empty) * 1000.0 / calls.max(1) as f64
        ));

        // By kind: a clock read around every call.
        let clock = {
            let n = 100_000;
            let began = Instant::now();
            let mut sink = 0u128;
            for _ in 0..n {
                let a = Instant::now();
                sink = sink.wrapping_add(a.elapsed().as_nanos());
            }
            std::hint::black_box(sink);
            began.elapsed().as_secs_f64() * 1e9 / f64::from(n)
        };
        for ((submit, cmds), (allocator, list)) in lists.iter().zip(&pairs) {
            let version = self.version_of.get(*submit).copied().unwrap_or(0);
            // SAFETY: as in `record_once`.
            unsafe {
                allocator.Reset()?;
                list.Reset(allocator, None)?;
                for c in *cmds {
                    let a = Instant::now();
                    self.command(list, c, version);
                    let ns = a.elapsed().as_secs_f64() * 1e9;
                    by_kind.entry(kind(c)).or_default().1 += ns;
                }
                list.Close()?;
            }
        }
        out.push(format!("by kind (one round, a clock read around each call; the clock's pair, {clock:.0} ns, taken off):"));
        let mut kinds: Vec<_> = by_kind.iter().collect();
        kinds.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
        for (name, (n, ns)) in kinds {
            let each = (ns / *n as f64 - clock).max(0.0);
            out.push(format!(
                "  {name:<15} {n:>7} calls  {each:>7.0} ns a call  {:>7.2} ms",
                each * *n as f64 / 1e6
            ));
        }
        drop(pairs);

        // Several threads, each list on one of them, by turns.
        let shared = Shared(self);
        let shares: Vec<Vec<(usize, &[Cmd])>> =
            (0..threads).map(|t| lists.iter().skip(t).step_by(threads).copied().collect()).collect();
        let per_thread: Vec<Vec<Pair>> =
            shares.iter().map(|s| s.iter().map(|_| shared.0.pair()).collect::<Result<_>>()).collect::<Result<_>>()?;
        let mut walls = Vec::new();
        let mut busiest = Vec::new();
        let mut summed = Vec::new();
        for round in 0..=rounds {
            let began = Instant::now();
            let times: Vec<f64> = std::thread::scope(|s| {
                let handles: Vec<_> = shares
                    .iter()
                    .zip(&per_thread)
                    .map(|(share, pairs)| {
                        let shared = &shared;
                        s.spawn(move || shared.0.record_once(share, pairs, false))
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().map_err(|_| anyhow::anyhow!("a recording thread panicked"))?).collect::<Result<Vec<f64>>>()
            })?;
            let wall = began.elapsed().as_secs_f64() * 1e6;
            if round == 0 {
                continue; // warm
            }
            walls.push(wall);
            busiest.push(times.iter().copied().fold(0.0, f64::max));
            summed.push(times.iter().sum());
        }
        let summed = median(summed);
        out.push(format!(
            "{threads} threads: {:.2} ms from the first start to the last end (thread start included), the busiest thread {:.2} ms, all threads {:.2} ms: {:.0} ns a call",
            median(walls) / 1000.0,
            median(busiest) / 1000.0,
            summed / 1000.0,
            summed * 1000.0 / calls.max(1) as f64
        ));
        Ok(out)
    }
}
