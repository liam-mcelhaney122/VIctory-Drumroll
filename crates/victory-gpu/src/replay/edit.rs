//! Experiments on a list's commands: the same list with something left out
//! or put otherwise.

use std::collections::{HashMap, HashSet};

use super::wire::{ALL, Barrier, Cmd, NONE, Va, slot};

/// The buffer the clamped arguments of all clamp passes lie in, in lists
/// edited by [`clamps`].
pub const RESULTS: u32 = u32::MAX - 1;
/// The buffer texels are read back through (`play::pixel`).
pub const PROBE: u32 = u32::MAX - 2;
/// A buffer of the card's that depth goes through on the way there.
pub const SCRATCH: u32 = u32::MAX - 3;

const INDIRECT_ARGUMENT: i32 = 0x200;
const UNORDERED_ACCESS: i32 = 0x8;
const COPY_SOURCE: i32 = 0x800;

/// Drops what runs a pipeline of `psos`; how many commands that were.
pub fn skip_pipelines(cmds: Vec<Cmd>, psos: &HashSet<u32>) -> (Vec<Cmd>, u32) {
    let mut bound = NONE;
    let mut dropped = 0;
    let out = cmds
        .into_iter()
        .filter(|c| {
            if let Cmd::Pipeline { pso } = c {
                bound = *pso;
            }
            let drop = c.runs_shaders() && psos.contains(&bound);
            dropped += u32::from(drop);
            !drop
        })
        .collect();
    (out, dropped)
}

/// Drops unordered-access barriers; how many.
pub fn no_uav_barriers(cmds: Vec<Cmd>) -> (Vec<Cmd>, u32) {
    let mut dropped = 0;
    let out = cmds
        .into_iter()
        .filter_map(|c| match c {
            Cmd::Barriers { mut all } => {
                let n = all.len();
                all.retain(|b| !matches!(b, Barrier::Uav { .. }));
                dropped += (n - all.len()) as u32;
                (!all.is_empty()).then_some(Cmd::Barriers { all })
            }
            c => Some(c),
        })
        .collect();
    (out, dropped)
}

/// States a shader reads or writes a resource in, or that a buffer is bound in: the common
/// state, vertex and constant buffer, index buffer, unordered access, the two shader-resource
/// states, indirect argument. A move between two of them changes no layout of a texture that
/// is neither a target nor compressed; what it does on the card is wait.
const SHADER_STATES: i32 = 0x1 | 0x2 | 0x8 | 0x40 | 0x80 | 0x200;

/// Drops the moves of resources between states shaders use them in ([`SHADER_STATES`]: not
/// those to or from a render target, depth, copy or resolve state, nor halves of split
/// moves); how many. The states the card's driver keeps are then not the ones the list says:
/// an experiment for the time such moves cost, on a driver that does not need them to read
/// what was written.
pub fn no_shader_moves(cmds: Vec<Cmd>) -> (Vec<Cmd>, u32) {
    let mut dropped = 0;
    let out = cmds
        .into_iter()
        .filter_map(|c| match c {
            Cmd::Barriers { mut all } => {
                let n = all.len();
                all.retain(|b| {
                    !matches!(b, Barrier::Transition { flags: 0, before, after, .. }
                        if before & !SHADER_STATES == 0 && after & !SHADER_STATES == 0)
                });
                dropped += (n - all.len()) as u32;
                (n == 0 || !all.is_empty()).then_some(Cmd::Barriers { all })
            }
            c => Some(c),
        })
        .collect();
    (out, dropped)
}

/// Barriers only: what a list left out still does to the states of
/// resources.
pub fn barriers_only(cmds: Vec<Cmd>) -> Vec<Cmd> {
    cmds.into_iter()
        .filter(|c| matches!(c, Cmd::Barriers { .. }))
        .collect()
}

/// Joins the barrier calls with no work between them into one; how many
/// calls that saved.
pub fn merge_barriers(cmds: Vec<Cmd>) -> (Vec<Cmd>, u32) {
    let mut out: Vec<Cmd> = Vec::with_capacity(cmds.len());
    let mut open: Option<usize> = None;
    let mut saved = 0;
    for c in cmds {
        match c {
            Cmd::Barriers { all } => {
                if let Some(i) = open
                    && let Cmd::Barriers { all: have } = &mut out[i]
                {
                    for b in all {
                        join(have, b);
                    }
                    saved += 1;
                } else {
                    open = Some(out.len());
                    let mut have = Vec::new();
                    for b in all {
                        join(&mut have, b);
                    }
                    out.push(Cmd::Barriers { all: have });
                }
            }
            c => {
                if c.works() || matches!(c, Cmd::BeginQuery { .. } | Cmd::EndQuery { .. }) {
                    open = None;
                }
                out.push(c);
            }
        }
    }
    out.retain(|c| !matches!(c, Cmd::Barriers { all } if all.is_empty()));
    (out, saved)
}

/// Adds a barrier to a call's.
fn join(have: &mut Vec<Barrier>, b: Barrier) {
    match b {
        Barrier::Uav { res, .. } => {
            let covered = have
                .iter()
                .any(|h| matches!(h, Barrier::Uav { res: r, .. } if *r == res || *r == NONE));
            if covered {
                return;
            }
            if res == NONE {
                have.retain(|h| !matches!(h, Barrier::Uav { .. }));
            }
            have.push(b);
        }
        Barrier::Transition {
            flags: 0,
            res,
            sub,
            before,
            after,
        } => {
            // The last one of this resource, if it is of the same part of it.
            let last = have
                .iter()
                .rposition(|h| matches!(h, Barrier::Transition { res: r, .. } if *r == res));
            if let Some(i) = last
                && let Barrier::Transition {
                    flags: 0,
                    sub: s,
                    before: first,
                    after: until,
                    ..
                } = have[i]
                && s == sub
                && until == before
            {
                if first != after {
                    have[i] = Barrier::Transition {
                        flags: 0,
                        res,
                        sub,
                        before: first,
                        after,
                    };
                } else {
                    have.remove(i);
                    if after == UNORDERED_ACCESS {
                        // Still a wait for the writes before.
                        join(have, Barrier::Uav { flags: 0, res });
                    }
                }
                return;
            }
            have.push(b);
        }
        b => have.push(b),
    }
}

/// A clamp pass of ours found in a list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clamp {
    /// The command that dispatches it.
    pub at: usize,
    /// The scratch buffer it writes the arguments to, from its start.
    pub scratch: u32,
    pub bytes: u64,
    /// The scratch holds a second set of indirect dispatch records.
    pub split: bool,
    /// Where its arguments are in [`RESULTS`].
    pub result: u64,
}

/// The clamp passes of a list (`psos`: the clamp's pipelines), given places
/// in the results from `next` on.
pub fn find_clamps(cmds: &[Cmd], psos: &HashSet<u32>, next: &mut u64) -> Vec<Clamp> {
    let (mut bound, mut constants, mut to) = (NONE, [0u32; 6], None);
    let mut found = Vec::new();
    for (at, c) in cmds.iter().enumerate() {
        match c {
            Cmd::Pipeline { pso } => bound = *pso,
            Cmd::Constants {
                graphics: false,
                param: 0,
                offset,
                values,
            } => {
                for (i, v) in values.iter().enumerate() {
                    if let Some(c) = constants.get_mut(*offset as usize + i) {
                        *c = *v;
                    }
                }
            }
            // The clamp's parameters: constants (kind, stride, records,
            // ...), arguments, count, then where it writes.
            Cmd::RootView {
                graphics: false,
                param: 3,
                va: Va::At { res, offset: 0 },
                ..
            } => to = Some(*res),
            Cmd::Dispatch { .. } if psos.contains(&bound) => {
                if let Some(scratch) = to {
                    let split = constants[0] == 2 && constants[4] & crate::indirect::SPLIT_FLAG != 0;
                    let mut bytes = u64::from(constants[1]) * u64::from(constants[2]);
                    if split {
                        let Some(both) = bytes.checked_mul(2).filter(|&n| u32::try_from(n).is_ok()) else {
                            continue;
                        };
                        bytes = both;
                    }
                    found.push(Clamp {
                        at,
                        scratch,
                        bytes,
                        split,
                        result: *next,
                    });
                    *next += bytes.next_multiple_of(256);
                }
            }
            _ => {}
        }
    }
    found
}

/// The list with a copy of what each clamp wrote into the results.
pub fn keep_clamped(cmds: Vec<Cmd>, clamps: &[Clamp]) -> anyhow::Result<Vec<Cmd>> {
    let mut out = Vec::with_capacity(cmds.len() + 3 * clamps.len());
    let mut open = None;
    let mut copied = 0;
    for (at, mut c) in cmds.into_iter().enumerate() {
        if let Some(clamp) = clamps.iter().find(|c| c.at == at) {
            open = Some(*clamp);
        }
        let (Some(clamp), Cmd::Barriers { all }) = (open, &mut c) else {
            out.push(c);
            continue;
        };
        // BEGIN_ONLY leaves the buffer inaccessible until END_ONLY.
        let Some(i) = all.iter().position(|b| {
            matches!(b,
                Barrier::Transition { flags, res, after: INDIRECT_ARGUMENT, .. }
                    if flags & 1 == 0 && *res == clamp.scratch
            )
        }) else {
            out.push(c);
            continue;
        };
        // Later barriers in the same call can change its state again.
        let rest = all.split_off(i + 1);
        out.push(c);
        let moved = |before, after| Cmd::Barriers {
            all: vec![Barrier::Transition {
                flags: 0,
                res: clamp.scratch,
                sub: ALL,
                before,
                after,
            }],
        };
        out.push(moved(INDIRECT_ARGUMENT, COPY_SOURCE));
        out.push(Cmd::CopyBuffer {
            dst: RESULTS,
            dst_at: clamp.result,
            src: clamp.scratch,
            src_at: 0,
            len: clamp.bytes,
        });
        out.push(moved(COPY_SOURCE, INDIRECT_ARGUMENT));
        if !rest.is_empty() {
            out.push(Cmd::Barriers { all: rest });
        }
        open = None;
        copied += 1;
    }
    anyhow::ensure!(
        copied == clamps.len(),
        "clamp capture has no completed scratch transition in its command list"
    );
    Ok(out)
}

/// The list without its clamp passes and the barriers of their scratch
/// buffers; what they bounded is read from the results instead.
pub fn skip_clamps(cmds: Vec<Cmd>, clamps: &[Clamp]) -> Vec<Cmd> {
    let scratches: HashSet<u32> = clamps.iter().map(|c| c.scratch).collect();
    let by_at: HashMap<usize, &Clamp> = clamps.iter().map(|c| (c.at, c)).collect();
    let mut last: HashMap<u32, u64> = HashMap::new();
    let mut out = Vec::with_capacity(cmds.len());
    for (at, c) in cmds.into_iter().enumerate() {
        if let Some(clamp) = by_at.get(&at) {
            last.insert(clamp.scratch, clamp.result);
            continue;
        }
        match c {
            Cmd::Barriers { mut all } => {
                let of_scratch = |b: &Barrier| matches!(b, Barrier::Transition { res, .. } if scratches.contains(res));
                if all.iter().any(of_scratch) {
                    // The waits made with the scratch buffer's moves are the
                    // clamp's too.
                    all.retain(|b| !of_scratch(b) && !matches!(b, Barrier::Uav { res: NONE, .. }));
                }
                if !all.is_empty() {
                    out.push(Cmd::Barriers { all });
                }
            }
            Cmd::Indirect {
                signature,
                most,
                args,
                at,
                count,
                count_at,
            } if last.contains_key(&args) => {
                let result = last.get(&args).copied().unwrap_or(0);
                out.push(Cmd::Indirect {
                    signature,
                    most,
                    args: RESULTS,
                    at: result + at,
                    count,
                    count_at,
                });
            }
            c => out.push(c),
        }
    }
    out
}

/// The root signature, pipeline and table of the batched clamp
/// (`crate::indirect::batch`), and the scratch buffer it writes in the
/// first list of the frame (the next lists' are the ids before it), in lists
/// edited by [`batch_clamps`].
pub const BATCH_ROOT: u32 = u32::MAX - 2;
pub const BATCH: u32 = u32::MAX - 3;
pub const BATCH_JOBS: u32 = u32::MAX - 4;
pub const BATCH_SCRATCH: u32 = u32::MAX - 16;

/// What [`batch_clamps`] did to a list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batched {
    /// Clamp passes before; after; the records the latter clamp.
    pub clamps: u32,
    pub batches: u32,
    pub jobs: u32,
    /// The bytes of the scratch buffer.
    pub scratch: u64,
    /// Lists kept intact because they contain a split clamp.
    pub split_lists: usize,
}

/// A clamp batch being filled by [`batch_clamps`].
struct Batch {
    /// Where its table is in the jobs, and its root views in the list.
    table: usize,
    at: usize,
    sources: Vec<u32>,
    /// By source, offset and kind: the job, and how often it is read.
    known: HashMap<(u32, u64, u32), (u32, u32)>,
    n: u32,
    base: u64,
}

/// The list with its clamps done in batches, as `crate::draw` does with
/// `VICTORY_INDIRECT_BATCH`: one pass at the first execution after a
/// point where arguments may have changed (a wait for shader writes, with
/// dispatches since the batch before it; or a draw, with dispatches since
/// the last wait). `careful`: before indirect dispatches too, with
/// dispatches since the last wait. `compute`: the pipelines that are compute
/// ones. The tables go to `jobs` (the contents of [`BATCH_JOBS`]).
pub fn batch_clamps(
    cmds: Vec<Cmd>,
    psos: &HashSet<u32>,
    compute: &HashSet<u32>,
    scratch: u32,
    careful: bool,
    jobs: &mut Vec<u8>,
) -> (Vec<Cmd>, Batched) {
    use crate::indirect::batch::{JOBS, SLOT, SOURCES, TIMES, job};
    const DISPATCH: u32 = 2;
    let mut done = Batched::default();
    let scratches: HashSet<u32> = {
        let mut next = 0;
        let found = find_clamps(&cmds, psos, &mut next);
        // The replay batch format has one output record per job.
        if found.iter().any(|clamp| clamp.split) {
            done.split_lists = 1;
            return (cmds, done);
        }
        found.iter().map(|c| c.scratch).collect()
    };
    if scratches.is_empty() {
        return (cmds, done);
    }
    let of_clamp =
        |b: &Barrier| matches!(b, Barrier::Transition { res, .. } if scratches.contains(res));
    let moved = |before, after| Barrier::Transition {
        flags: 0,
        res: scratch,
        sub: ALL,
        before,
        after,
    };
    // What the last clamp into a scratch buffer clamped: source, offset,
    // kind.
    let mut clamps: HashMap<u32, (u32, u64, u32)> = HashMap::new();
    let (mut bound, mut constants, mut views) = (NONE, [0u32; 6], [(NONE, 0u64); 5]);
    let mut out: Vec<Cmd> = Vec::with_capacity(cmds.len());
    let mut open: Option<Batch> = None;
    let (mut written, mut dirty, mut readable) = (true, true, false);
    let mut cmds = cmds.into_iter().peekable();
    while let Some(c) = cmds.next() {
        match &c {
            // A clamp's own commands: its root signature and all it sets.
            Cmd::RootSignature {
                graphics: false, ..
            } if matches!(cmds.peek(), Some(Cmd::Pipeline { pso }) if psos.contains(pso)) => {}
            Cmd::Pipeline { pso } => {
                bound = *pso;
                if !psos.contains(pso) {
                    out.push(c);
                }
            }
            Cmd::Constants {
                graphics: false,
                values,
                offset,
                ..
            } if psos.contains(&bound) => {
                for (i, v) in values.iter().enumerate() {
                    if let Some(c) = constants.get_mut(*offset as usize + i) {
                        *c = *v;
                    }
                }
            }
            Cmd::RootView {
                graphics: false,
                param,
                va: Va::At { res, offset },
                ..
            } if psos.contains(&bound) => {
                if let Some(v) = views.get_mut(*param as usize) {
                    *v = (*res, *offset);
                }
            }
            Cmd::Dispatch { .. } if psos.contains(&bound) => {
                done.clamps += 1;
                let (source, offset) = views[1];
                clamps.insert(
                    views[3].0,
                    (source, offset + u64::from(constants[3]), constants[0]),
                );
                // What it was clamped for follows: a batch is open by then.
                let full =
                    |o: &Batch| !o.sources.contains(&source) && o.sources.len() == SOURCES;
                if dirty && (constants[0] != DISPATCH || careful) || open.as_ref().is_some_and(full)
                {
                    open = None;
                }
                if open.is_some() {
                    continue;
                }
                done.batches += 1;
                let table = jobs.len();
                jobs.resize(table + 16 + 16 * 2048, 0);
                out.push(Cmd::Barriers {
                    all: vec![
                        Barrier::Uav {
                            flags: 0,
                            res: NONE,
                        },
                        moved(if readable { INDIRECT_ARGUMENT } else { 0 }, UNORDERED_ACCESS),
                    ],
                });
                readable = true;
                out.push(Cmd::RootSignature {
                    graphics: false,
                    root: BATCH_ROOT,
                });
                out.push(Cmd::Pipeline { pso: BATCH });
                let at = out.len();
                let mut view = |kind, param: usize, res, offset| {
                    out.push(Cmd::RootView {
                        graphics: false,
                        kind,
                        param: param as u32,
                        va: Va::At { res, offset },
                    });
                };
                for i in 0..SOURCES {
                    view(slot::SRV, i, source, 0);
                }
                view(slot::SRV, SOURCES, BATCH_JOBS, table as u64);
                view(slot::UAV, SOURCES + 1, scratch, 0);
                view(slot::UAV, SOURCES + 2, views[4].0, views[4].1);
                out.push(Cmd::Dispatch {
                    groups: [JOBS.div_ceil(64), 1, 1],
                });
                out.push(Cmd::Barriers {
                    all: vec![moved(UNORDERED_ACCESS, INDIRECT_ARGUMENT)],
                });
                open = Some(Batch {
                    table,
                    at,
                    sources: Vec::new(),
                    known: HashMap::new(),
                    n: 0,
                    base: done.scratch,
                });
                (written, dirty) = (false, false);
            }
            Cmd::Barriers { all } => {
                if all.iter().any(of_clamp) {
                    continue;
                }
                let waits = |b: &Barrier| matches!(b, Barrier::Uav { res: NONE, .. });
                if all.iter().any(waits) {
                    if written {
                        open = None;
                    }
                    dirty = false;
                }
                out.push(c);
            }
            Cmd::Indirect {
                signature,
                most,
                args,
                at,
                count,
                count_at,
            } if clamps.contains_key(args) => {
                let (source, offset, kind) = clamps.get(args).copied().unwrap_or_default();
                let Some(o) = &mut open else {
                    // Not clamped by any batch: left out, which shows.
                    continue;
                };
                let slot = match o.sources.iter().position(|&s| s == source) {
                    Some(i) => i,
                    None => {
                        o.sources.push(source);
                        let i = o.sources.len() - 1;
                        if let Some(Cmd::RootView {
                            va: Va::At { res, .. },
                            ..
                        }) = out.get_mut(o.at + i)
                        {
                            *res = source;
                        }
                        i
                    }
                };
                let offset = offset + at;
                let entry = o.known.entry((source, offset, kind)).or_insert((o.n, 0));
                entry.1 += 1;
                let (i, times) = *entry;
                if i == o.n {
                    o.n += 1;
                    done.jobs += 1;
                    done.scratch = o.base + u64::from(o.n * SLOT);
                    // Wider than the live pass where its table is longer.
                    if let Some(Cmd::Dispatch { groups }) = out.get_mut(o.at + SOURCES + 3) {
                        groups[0] = groups[0].max(o.n.div_ceil(64));
                    }
                }
                let place = o.base + u64::from(i * SLOT);
                let words = [
                    job(slot as u32, kind, times.min(TIMES)),
                    offset as u32,
                    place as u32,
                    0,
                ];
                let mut put = |at: usize, w: u32| {
                    jobs[o.table + at..o.table + at + 4].copy_from_slice(&w.to_le_bytes());
                };
                for (k, w) in words.into_iter().enumerate() {
                    put(16 + 16 * i as usize + 4 * k, w);
                }
                put(0, o.n);
                out.push(Cmd::Indirect {
                    signature: *signature,
                    most: *most,
                    args: scratch,
                    at: place,
                    count: *count,
                    count_at: *count_at,
                });
                if compute.contains(&bound) {
                    (written, dirty) = (true, true);
                }
            }
            Cmd::Dispatch { .. } => {
                (written, dirty) = (true, true);
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    if readable {
        out.push(Cmd::Barriers {
            all: vec![moved(INDIRECT_ARGUMENT, 0)],
        });
    }
    (out, done)
}

/// A buffer of ours of [`FILL_BYTES`] zeros: the records indirect executions read in a list
/// edited by [`work`] with [`Work::None`].
pub const ZEROS: u32 = u32::MAX - 5;
/// The same with a one in every dword: a dispatch of one group, a draw of one vertex (no
/// primitive of any list or strip).
pub const ONES: u32 = u32::MAX - 6;
pub const FILL_BYTES: u64 = 64 << 10;

/// How much the commands that run a pipeline do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Work {
    #[default]
    Recorded,
    /// Nothing: no instance, no group, records of zeros. What is left is the price of the
    /// commands themselves.
    None,
    /// The least: one group of a dispatch that had any, one instance of a draw; an indirect
    /// execution reads a record of ones. What a pass costs to start.
    Least,
}

/// Which of the commands that run a pipeline an experiment is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Of {
    #[default]
    All,
    /// Direct dispatches (with `records=direct`: every dispatch).
    Dispatches,
    /// Direct draws and mesh dispatches.
    Draws,
}

impl Of {
    pub fn has(self, c: &Cmd) -> bool {
        match (self, c) {
            (Of::All, c) => c.runs_shaders(),
            (Of::Dispatches, Cmd::Dispatch { .. }) => true,
            (Of::Draws, Cmd::Draw { .. } | Cmd::DrawIndexed { .. } | Cmd::DispatchMesh { .. }) => true,
            _ => false,
        }
    }
}

/// The list with its draws, dispatches and indirect executions (those `of` names) doing as
/// much as `work` says; how many were changed. Everything else (pipelines, root arguments,
/// barriers) is left in.
pub fn work(cmds: Vec<Cmd>, work: Work, of: Of) -> (Vec<Cmd>, u32) {
    if work == Work::Recorded {
        return (cmds, 0);
    }
    let none = work == Work::None;
    let least = |g: [u32; 3]| if none || g.contains(&0) { [0; 3] } else { [1; 3] };
    let mut changed = 0;
    let out = cmds
        .into_iter()
        .map(|c| {
            if !of.has(&c) {
                return c;
            }
            changed += 1;
            match c {
                Cmd::Draw { vertices, instances, first, first_instance } => Cmd::Draw {
                    vertices,
                    instances: if none { 0 } else { instances.min(1) },
                    first,
                    first_instance,
                },
                Cmd::DrawIndexed { indices, instances, first, base, first_instance } => Cmd::DrawIndexed {
                    indices,
                    instances: if none { 0 } else { instances.min(1) },
                    first,
                    base,
                    first_instance,
                },
                Cmd::Dispatch { groups } => Cmd::Dispatch { groups: least(groups) },
                Cmd::DispatchMesh { groups } => Cmd::DispatchMesh { groups: least(groups) },
                Cmd::Indirect { signature, most, .. } => Cmd::Indirect {
                    signature,
                    // (a record is 256 bytes at most here: the title's are 12 to 20)
                    most: most.min((FILL_BYTES / 256) as u32),
                    args: if none { ZEROS } else { ONES },
                    at: 0,
                    count: NONE,
                    count_at: 0,
                },
                c => c,
            }
        })
        .collect();
    (out, changed)
}

/// Kinds of commands an experiment leaves out of a list ([`leave_out`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Leave {
    /// Draws, dispatches and indirect executions.
    pub runs: bool,
    /// Direct dispatches alone; direct draws and mesh dispatches alone.
    pub dispatches: bool,
    pub draws: bool,
    /// Pipeline binds. Only with `runs`: a draw must not find another kind of pipeline.
    pub pipelines: bool,
    /// Root signatures and all that is bound through them, and the descriptor heaps. Only with
    /// `runs`.
    pub roots: bool,
    /// Targets, viewports, scissors, blend factor, stencil reference, depth bounds, topology,
    /// index and vertex buffers. Only with `runs`.
    pub targets: bool,
    /// Copies, resolves, clears, discards, immediate writes and queries.
    pub copies: bool,
}

impl Leave {
    pub fn any(&self) -> bool {
        *self != Leave::default()
    }

    /// From `runs+pipelines+roots+targets+copies` (or `state` for the three in the middle);
    /// `dispatches` or `draws` in place of `runs` for those alone.
    pub fn parse(text: &str) -> Result<Leave, String> {
        let mut l = Leave::default();
        for word in text.split('+').filter(|w| !w.is_empty()) {
            match word {
                "runs" => l.runs = true,
                "dispatches" => l.dispatches = true,
                "draws" => l.draws = true,
                "pipelines" => l.pipelines = true,
                "roots" => l.roots = true,
                "targets" => l.targets = true,
                "copies" => l.copies = true,
                "state" => (l.pipelines, l.roots, l.targets) = (true, true, true),
                other => {
                    return Err(format!("{other}: not runs, dispatches, draws, pipelines, roots, targets, copies or state"));
                }
            }
        }
        if (l.pipelines || l.roots || l.targets) && !l.runs {
            return Err("pipelines, roots and targets can only be left out together with runs".into());
        }
        Ok(l)
    }
}

/// The list without the kinds of commands `leave` names; how many that were.
pub fn leave_out(cmds: Vec<Cmd>, leave: Leave) -> (Vec<Cmd>, u32) {
    let mut dropped = 0;
    let out = cmds
        .into_iter()
        .filter(|c| {
            let drop = match c {
                c if c.runs_shaders() => {
                    leave.runs || (leave.dispatches && Of::Dispatches.has(c)) || (leave.draws && Of::Draws.has(c))
                }
                Cmd::Pipeline { .. } => leave.pipelines,
                Cmd::RootSignature { .. }
                | Cmd::Table { .. }
                | Cmd::Constants { .. }
                | Cmd::RootView { .. }
                | Cmd::Heaps { .. } => leave.roots,
                Cmd::Targets { .. }
                | Cmd::Viewports { .. }
                | Cmd::Scissors { .. }
                | Cmd::BlendFactor { .. }
                | Cmd::StencilRef { .. }
                | Cmd::DepthBounds { .. }
                | Cmd::Topology { .. }
                | Cmd::IndexBuffer { .. }
                | Cmd::VertexBuffers { .. } => leave.targets,
                Cmd::Barriers { .. } => false,
                // What is left: copies, resolves, clears, discards, immediate writes, queries.
                _ => leave.copies,
            };
            dropped += u32::from(drop);
            !drop
        })
        .collect();
    (out, dropped)
}

/// Each command that runs a pipeline of `psos` sent `times` times in a row, so that what one
/// costs shows `times` as large (of a pass whose result does not depend on what it wrote
/// itself: a second run then does the same work); how many commands were added.
pub fn repeat(cmds: Vec<Cmd>, psos: &HashSet<u32>, times: u32) -> (Vec<Cmd>, u32) {
    let (mut bound, mut added) = (NONE, 0);
    let mut out = Vec::with_capacity(cmds.len());
    for c in cmds {
        if let Cmd::Pipeline { pso } = &c {
            bound = *pso;
        }
        if c.runs_shaders() && psos.contains(&bound) {
            for _ in 1..times {
                out.push(c.clone());
                added += 1;
            }
        }
        out.push(c);
    }
    (out, added)
}

/// Every scissor rectangle one texel, the first of the target: draws run their vertex or mesh
/// stage and shade a pixel at the most. (Not an empty rectangle: with those the picture of a
/// frame came out as with the title's own, on an RTX 3080 Ti, 2026-11-26.)
pub fn no_pixels(cmds: Vec<Cmd>) -> Vec<Cmd> {
    cmds.into_iter()
        .map(|c| match c {
            Cmd::Scissors { all } => Cmd::Scissors { all: vec![[0, 0, 1, 1]; all.len()] },
            c => c,
        })
        .collect()
}

/// What the one record of an indirect execution runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Record {
    Draw,
    DrawIndexed,
    Dispatch,
    DispatchMesh,
}

impl Record {
    /// Of a command signature's arguments (`D3D12_INDIRECT_ARGUMENT_TYPE` first in each): one
    /// that is the draw or dispatch alone. With vertex buffers, constants or views beside it
    /// the record is not one a direct call stands for.
    pub fn of(args: &[[u32; 4]]) -> Option<Record> {
        match args {
            [[0, ..]] => Some(Record::Draw),
            [[1, ..]] => Some(Record::DrawIndexed),
            [[2, ..]] => Some(Record::Dispatch),
            [[10, ..]] => Some(Record::DispatchMesh),
            _ => None,
        }
    }

    pub fn bytes(self) -> u64 {
        match self {
            Record::Draw => 16,
            Record::DrawIndexed => 20,
            Record::Dispatch | Record::DispatchMesh => 12,
        }
    }

    /// The direct call of a record's bytes.
    pub fn call(self, bytes: &[u8]) -> Option<Cmd> {
        let w = |i: usize| Some(u32::from_le_bytes(bytes.get(4 * i..4 * i + 4)?.try_into().ok()?));
        Some(match self {
            Record::Draw => Cmd::Draw { vertices: w(0)?, instances: w(1)?, first: w(2)?, first_instance: w(3)? },
            Record::DrawIndexed => Cmd::DrawIndexed {
                indices: w(0)?,
                instances: w(1)?,
                first: w(2)?,
                base: w(3)? as i32,
                first_instance: w(4)?,
            },
            Record::Dispatch => Cmd::Dispatch { groups: [w(0)?, w(1)?, w(2)?] },
            Record::DispatchMesh => Cmd::DispatchMesh { groups: [w(0)?, w(1)?, w(2)?] },
        })
    }
}

/// Whether a direct call does nothing: no vertex, instance or group.
pub fn empty(c: &Cmd) -> bool {
    match c {
        Cmd::Draw { vertices: n, instances, .. } | Cmd::DrawIndexed { indices: n, instances, .. } => {
            *n == 0 || *instances == 0
        }
        Cmd::Dispatch { groups } | Cmd::DispatchMesh { groups } => groups.contains(&0),
        _ => false,
    }
}

/// An indirect execution of one record whose record is kept from a first run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kept {
    /// The command that executes it.
    pub at: usize,
    pub record: Record,
    /// The buffer it reads the record from, and where.
    pub args: u32,
    pub offset: u64,
    /// Where the record is in [`RESULTS`].
    pub result: u64,
}

/// The indirect executions of a list that a direct call can stand for: one record, no count
/// buffer, a signature of `simple`. They get places in the results from `next` on.
pub fn find_records(cmds: &[Cmd], simple: &HashMap<u32, Record>, next: &mut u64) -> Vec<Kept> {
    let mut found = Vec::new();
    for (at, c) in cmds.iter().enumerate() {
        if let Cmd::Indirect { signature, most: 1, args, at: offset, count: NONE, .. } = c
            && let Some(&record) = simple.get(signature)
        {
            found.push(Kept { at, record, args: *args, offset: *offset, result: *next });
            *next += 32;
        }
    }
    found
}

/// The list with a copy of each kept record into [`RESULTS`] right before its execution.
/// `states`: the states explicit barriers left buffers in so far in this submission (a buffer
/// not in it is in the common state and is read without a move).
pub fn keep_records(cmds: Vec<Cmd>, kept: &[Kept], states: &mut HashMap<u32, i32>) -> Vec<Cmd> {
    let by_at: HashMap<usize, &Kept> = kept.iter().map(|k| (k.at, k)).collect();
    let mut out = Vec::with_capacity(cmds.len() + 3 * kept.len());
    for (at, c) in cmds.into_iter().enumerate() {
        if let Cmd::Barriers { all } = &c {
            for b in all {
                // (the first half of a split move leaves the state as it was)
                if let Barrier::Transition { flags, res, after, .. } = b
                    && flags & 1 == 0
                {
                    states.insert(*res, *after);
                }
            }
        }
        if let Some(k) = by_at.get(&at) {
            let state = states.get(&k.args).copied().unwrap_or(0);
            let moved = |before, after| Cmd::Barriers {
                all: vec![Barrier::Transition { flags: 0, res: k.args, sub: ALL, before, after }],
            };
            if state != 0 {
                out.push(moved(state, COPY_SOURCE));
            }
            out.push(Cmd::CopyBuffer {
                dst: RESULTS,
                dst_at: k.result,
                src: k.args,
                src_at: k.offset,
                len: k.record.bytes(),
            });
            if state != 0 {
                out.push(moved(COPY_SOURCE, state));
            }
        }
        out.push(c);
    }
    out
}

/// What [`direct`] made of a list's kept executions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Direct {
    pub calls: u32,
    /// Of them, calls that do nothing: a record of no vertex, instance or group.
    pub empty: u32,
}

/// The list with direct calls in place of the kept executions, their records read from
/// `results` (the contents of [`RESULTS`] after the first run). `drop_empty`: a call that does
/// nothing is left out.
pub fn direct(cmds: Vec<Cmd>, kept: &[Kept], results: &[u8], drop_empty: bool) -> (Vec<Cmd>, Direct) {
    let by_at: HashMap<usize, &Kept> = kept.iter().map(|k| (k.at, k)).collect();
    let mut done = Direct::default();
    let mut out = Vec::with_capacity(cmds.len());
    for (at, c) in cmds.into_iter().enumerate() {
        let call = by_at.get(&at).filter(|_| matches!(c, Cmd::Indirect { .. })).and_then(|k| {
            let from = usize::try_from(k.result).ok()?;
            k.record.call(results.get(from..from + k.record.bytes() as usize)?)
        });
        match call {
            Some(call) => {
                done.calls += 1;
                let nothing = empty(&call);
                done.empty += u32::from(nothing);
                if !(nothing && drop_empty) {
                    out.push(call);
                }
            }
            None => out.push(c),
        }
    }
    (out, done)
}

/// The list with the kept executions reading their records from [`RESULTS`].
pub fn from_results(cmds: Vec<Cmd>, kept: &[Kept]) -> Vec<Cmd> {
    let by_at: HashMap<usize, &Kept> = kept.iter().map(|k| (k.at, k)).collect();
    cmds.into_iter()
        .enumerate()
        .map(|(at, c)| match (by_at.get(&at), c) {
            (Some(k), Cmd::Indirect { signature, most, count, count_at, .. }) => {
                Cmd::Indirect { signature, most, args: RESULTS, at: k.result, count, count_at }
            }
            (_, c) => c,
        })
        .collect()
}

/// The list without the clamp passes of the kept executions: the dispatches of `clamps`
/// (their pipelines), the moves of the buffers the executions read (the clamps' scratch
/// buffers: nothing else reads them once the executions do not) and the waits made in the same
/// barrier calls, which are the clamps' too. How many dispatches and barrier calls went.
pub fn drop_clamps(cmds: Vec<Cmd>, kept: &[Kept], clamps: &HashSet<u32>) -> (Vec<Cmd>, u32, u32) {
    let scratches: HashSet<u32> = kept.iter().map(|k| k.args).collect();
    let (mut bound, mut passes, mut calls) = (NONE, 0, 0);
    let mut out = Vec::with_capacity(cmds.len());
    for c in cmds {
        match c {
            Cmd::Pipeline { pso } => {
                bound = pso;
                out.push(c);
            }
            Cmd::Dispatch { .. } if clamps.contains(&bound) => passes += 1,
            Cmd::Barriers { mut all } => {
                let of_scratch = |b: &Barrier| matches!(b, Barrier::Transition { res, .. } if scratches.contains(res));
                if all.iter().any(of_scratch) {
                    all.retain(|b| !of_scratch(b) && !matches!(b, Barrier::Uav { res: NONE, .. }));
                    calls += 1;
                }
                if !all.is_empty() {
                    out.push(Cmd::Barriers { all });
                }
            }
            c => out.push(c),
        }
    }
    (out, passes, calls)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pso(pso: u32) -> Cmd {
        Cmd::Pipeline { pso }
    }
    fn go() -> Cmd {
        Cmd::Dispatch { groups: [1, 1, 1] }
    }
    fn uav(res: u32) -> Barrier {
        Barrier::Uav { flags: 0, res }
    }
    fn moved(res: u32, before: i32, after: i32) -> Barrier {
        Barrier::Transition {
            flags: 0,
            res,
            sub: ALL,
            before,
            after,
        }
    }
    fn barriers(all: &[Barrier]) -> Cmd {
        Cmd::Barriers { all: all.to_vec() }
    }

    #[test]
    fn pipelines_are_skipped() {
        let list = vec![
            pso(1),
            go(),
            pso(2),
            go(),
            go(),
            Cmd::CopyResource { dst: 1, src: 2 },
            pso(1),
            go(),
        ];
        let (out, n) = skip_pipelines(list.clone(), &HashSet::from([2]));
        assert_eq!(n, 2);
        assert_eq!(
            out,
            vec![
                pso(1),
                go(),
                pso(2),
                Cmd::CopyResource { dst: 1, src: 2 },
                pso(1),
                go()
            ]
        );
        assert_eq!(skip_pipelines(list.clone(), &HashSet::new()), (list.clone(), 0));
        // Three times each run of pipeline 2: two more of each of its two.
        let (out, added) = repeat(list.clone(), &HashSet::from([2]), 3);
        assert_eq!(added, 4);
        assert_eq!(out[..9], [pso(1), go(), pso(2), go(), go(), go(), go(), go(), go()]);
        assert_eq!(out.len(), list.len() + 4);
        assert_eq!(repeat(list.clone(), &HashSet::from([2]), 1), (list, 0));
    }

    fn indirect(signature: u32, args: u32, at: u64) -> Cmd {
        Cmd::Indirect { signature, most: 1, args, at, count: NONE, count_at: 0 }
    }

    #[test]
    fn work_is_taken_out_and_the_rest_left_in() {
        let list = vec![
            pso(1),
            Cmd::Dispatch { groups: [4, 2, 1] },
            Cmd::Dispatch { groups: [4, 0, 1] },
            Cmd::DispatchMesh { groups: [9, 1, 1] },
            Cmd::Draw { vertices: 3, instances: 7, first: 1, first_instance: 2 },
            Cmd::DrawIndexed { indices: 6, instances: 0, first: 0, base: -1, first_instance: 0 },
            barriers(&[uav(0)]),
            Cmd::Indirect { signature: 5, most: 4000, args: 9, at: 64, count: 8, count_at: 4 },
        ];
        assert_eq!(work(list.clone(), Work::Recorded, Of::All), (list.clone(), 0));
        let (none, n) = work(list.clone(), Work::None, Of::All);
        assert_eq!(n, 6);
        assert_eq!(
            none,
            vec![
                pso(1),
                Cmd::Dispatch { groups: [0; 3] },
                Cmd::Dispatch { groups: [0; 3] },
                Cmd::DispatchMesh { groups: [0; 3] },
                Cmd::Draw { vertices: 3, instances: 0, first: 1, first_instance: 2 },
                Cmd::DrawIndexed { indices: 6, instances: 0, first: 0, base: -1, first_instance: 0 },
                barriers(&[uav(0)]),
                Cmd::Indirect { signature: 5, most: 256, args: ZEROS, at: 0, count: NONE, count_at: 0 },
            ]
        );
        let (least, _) = work(list.clone(), Work::Least, Of::All);
        assert_eq!(least[1], Cmd::Dispatch { groups: [1; 3] });
        // A dispatch of no group stays one.
        assert_eq!(least[2], Cmd::Dispatch { groups: [0; 3] });
        assert_eq!(least[3], Cmd::DispatchMesh { groups: [1; 3] });
        assert_eq!(least[4], Cmd::Draw { vertices: 3, instances: 1, first: 1, first_instance: 2 });
        assert!(matches!(least[7], Cmd::Indirect { args: ONES, at: 0, count: NONE, .. }));
        // Of the dispatches alone, of the draws alone: the others stay as they are.
        let (out, n) = work(list.clone(), Work::None, Of::Dispatches);
        assert_eq!(n, 2);
        assert_eq!(out[1..3], [Cmd::Dispatch { groups: [0; 3] }, Cmd::Dispatch { groups: [0; 3] }]);
        assert_eq!(out[3..], list[3..]);
        let (out, n) = work(list.clone(), Work::Least, Of::Draws);
        assert_eq!(n, 3);
        assert_eq!(out[..3], list[..3]);
        assert_eq!(out[3], Cmd::DispatchMesh { groups: [1; 3] });
        assert_eq!(out[7], list[7]);
    }

    #[test]
    fn kinds_of_commands_are_left_out() {
        let list = vec![
            Cmd::Heaps { heaps: vec![1] },
            Cmd::RootSignature { graphics: false, root: 1 },
            pso(1),
            Cmd::Constants { graphics: false, param: 0, offset: 0, values: vec![1] },
            go(),
            barriers(&[uav(0)]),
            Cmd::Scissors { all: vec![[0, 0, 8, 8]] },
            Cmd::CopyResource { dst: 1, src: 2 },
        ];
        assert_eq!(Leave::parse(""), Ok(Leave::default()));
        assert!(Leave::parse("pipelines").is_err());
        assert!(Leave::parse("runs+nothing").is_err());
        let runs = Leave::parse("runs").unwrap();
        let (out, n) = leave_out(list.clone(), runs);
        assert_eq!((out.len(), n), (7, 1));
        assert!(!out.contains(&go()));
        assert_eq!(leave_out(list.clone(), Leave::parse("dispatches").unwrap()), (out, 1));
        assert_eq!(leave_out(list.clone(), Leave::parse("draws").unwrap()), (list.clone(), 0));
        let state = Leave::parse("runs+state").unwrap();
        assert_eq!(
            leave_out(list.clone(), state),
            (vec![barriers(&[uav(0)]), Cmd::CopyResource { dst: 1, src: 2 }], 6)
        );
        let all = Leave::parse("runs+state+copies").unwrap();
        assert_eq!(leave_out(list.clone(), all), (vec![barriers(&[uav(0)])], 7));
        assert_eq!(all, Leave { runs: true, dispatches: false, draws: false, pipelines: true, roots: true, targets: true, copies: true });
        assert_eq!(
            no_pixels(list)[6],
            Cmd::Scissors { all: vec![[0, 0, 1, 1]] }
        );
    }

    #[test]
    fn records_are_kept_and_called_directly() {
        assert_eq!(Record::of(&[[2, 0, 0, 0]]), Some(Record::Dispatch));
        assert_eq!(Record::of(&[[10, 0, 0, 0]]), Some(Record::DispatchMesh));
        // A vertex buffer beside the draw: not a record a direct call stands for.
        assert_eq!(Record::of(&[[3, 0, 0, 0], [0, 0, 0, 0]]), None);
        let simple = HashMap::from([(5, Record::Dispatch), (6, Record::DrawIndexed)]);
        let list = vec![
            barriers(&[uav(0), moved(9, 8, 0x200)]),
            pso(1),
            indirect(5, 9, 64),
            // Of a buffer no barrier of the submission moved: read as it is.
            indirect(6, 4, 0),
            // Not of a simple signature, and one with a count buffer: left as they are.
            indirect(7, 9, 0),
            Cmd::Indirect { signature: 5, most: 1, args: 9, at: 0, count: 3, count_at: 0 },
            pso(2),
            go(),
            barriers(&[moved(9, 0x200, 0)]),
        ];
        let mut next = 32;
        let kept = find_records(&list, &simple, &mut next);
        assert_eq!(next, 96);
        assert_eq!(
            kept,
            vec![
                Kept { at: 2, record: Record::Dispatch, args: 9, offset: 64, result: 32 },
                Kept { at: 3, record: Record::DrawIndexed, args: 4, offset: 0, result: 64 },
            ]
        );
        let mut states = HashMap::new();
        let with_copies = keep_records(list.clone(), &kept, &mut states);
        assert_eq!(
            with_copies[2..7],
            [
                barriers(&[moved(9, 0x200, 0x800)]),
                Cmd::CopyBuffer { dst: RESULTS, dst_at: 32, src: 9, src_at: 64, len: 12 },
                barriers(&[moved(9, 0x800, 0x200)]),
                indirect(5, 9, 64),
                Cmd::CopyBuffer { dst: RESULTS, dst_at: 64, src: 4, src_at: 0, len: 20 },
            ]
        );
        assert_eq!(with_copies.len(), list.len() + 4);
        // (the list's last barrier left the buffer in the common state)
        assert_eq!(states.get(&9), Some(&0));

        let mut results = vec![0u8; 96];
        for (i, w) in [3u32, 2, 1].into_iter().enumerate() {
            results[32 + 4 * i..36 + 4 * i].copy_from_slice(&w.to_le_bytes());
        }
        // The draw's record is of no index: a call that does nothing.
        let (out, done) = direct(list.clone(), &kept, &results, false);
        assert_eq!(done, Direct { calls: 2, empty: 1 });
        assert_eq!(out[2], Cmd::Dispatch { groups: [3, 2, 1] });
        assert_eq!(
            out[3],
            Cmd::DrawIndexed { indices: 0, instances: 0, first: 0, base: 0, first_instance: 0 }
        );
        assert_eq!(out[4..], list[4..]);
        let (out, done) = direct(list.clone(), &kept, &results, true);
        assert_eq!((out.len(), done.empty), (list.len() - 1, 1));
        // Results that end early leave the execution as it was.
        let (out, done) = direct(list.clone(), &kept, &results[..40], false);
        assert_eq!((out, done), (list.clone(), Direct::default()));

        let read = from_results(list.clone(), &kept);
        assert_eq!(read[2], indirect(5, RESULTS, 32));
        assert_eq!(read[3], indirect(6, RESULTS, 64));
        assert_eq!(read[4..], list[4..]);

        // The clamp (pipeline 2) goes with the moves of the buffer it wrote and their wait;
        // the buffer no kept execution reads keeps its barriers.
        let (out, passes, calls) = drop_clamps(read, &kept, &HashSet::from([2]));
        assert_eq!((passes, calls), (1, 2));
        assert_eq!(
            out,
            vec![
                pso(1),
                indirect(5, RESULTS, 32),
                indirect(6, RESULTS, 64),
                indirect(7, 9, 0),
                Cmd::Indirect { signature: 5, most: 1, args: 9, at: 0, count: 3, count_at: 0 },
                pso(2),
            ]
        );
    }

    #[test]
    fn uav_barriers_are_dropped() {
        let list = vec![
            barriers(&[uav(0)]),
            go(),
            barriers(&[uav(1), moved(1, 8, 4)]),
        ];
        assert_eq!(
            no_uav_barriers(list.clone()),
            (vec![go(), barriers(&[moved(1, 8, 4)])], 2)
        );
        assert_eq!(
            barriers_only(list.clone()),
            vec![list[0].clone(), list[2].clone()]
        );
        // Moves between shader states go; those of a target or a copy, and waits, stay.
        let list = vec![
            barriers(&[moved(1, 8, 0xc0), uav(0)]),
            barriers(&[moved(1, 0xc0, 8), moved(2, 0, 0x200)]),
            go(),
            barriers(&[moved(3, 0xc0, 4), moved(4, 8, 0x800), moved(1, 0x40, 8)]),
            barriers(&[Barrier::Transition { flags: 1, res: 5, sub: ALL, before: 8, after: 0xc0 }]),
        ];
        let (out, n) = no_shader_moves(list.clone());
        assert_eq!(n, 4);
        assert_eq!(
            out,
            vec![
                barriers(&[uav(0)]),
                go(),
                barriers(&[moved(3, 0xc0, 4), moved(4, 8, 0x800)]),
                list[4].clone(),
            ]
        );
    }

    #[test]
    fn barriers_are_merged() {
        let list = vec![
            barriers(&[moved(1, 0, 8)]),
            pso(1),
            barriers(&[uav(2), moved(1, 8, 64)]),
            barriers(&[uav(0), uav(3)]),
            go(),
            // There and back again: nothing is left but the wait.
            barriers(&[moved(1, 8, 64)]),
            barriers(&[moved(1, 64, 8)]),
            go(),
            barriers(&[moved(4, 4, 128)]),
            barriers(&[moved(4, 128, 4)]),
        ];
        let (out, saved) = merge_barriers(list);
        assert_eq!(saved, 4);
        assert_eq!(
            out,
            vec![
                barriers(&[moved(1, 0, 64), uav(0)]),
                pso(1),
                go(),
                barriers(&[uav(1)]),
                go()
            ]
        );
        // Parts of a resource are not mixed up.
        let part = |sub, before, after| Barrier::Transition {
            flags: 0,
            res: 1,
            sub,
            before,
            after,
        };
        let list = vec![
            barriers(&[part(0, 4, 8)]),
            barriers(&[part(1, 4, 8)]),
            barriers(&[part(ALL, 8, 64)]),
        ];
        assert_eq!(
            merge_barriers(list).0,
            vec![barriers(&[part(0, 4, 8), part(1, 4, 8), part(ALL, 8, 64)])]
        );
    }

    #[test]
    fn clamp_copy_waits_for_the_end_of_a_split_transition() {
        let clamp = Clamp {
            at: 0,
            scratch: 7,
            bytes: 16,
            split: false,
            result: 256,
        };
        let transition = |flags| {
            barriers(&[Barrier::Transition {
                flags,
                res: clamp.scratch,
                sub: ALL,
                before: UNORDERED_ACCESS,
                after: INDIRECT_ARGUMENT,
            }])
        };
        let begin = transition(1);
        let end = transition(2);
        let pending = vec![
            go(),
            begin,
            barriers(&[moved(8, UNORDERED_ACCESS, INDIRECT_ARGUMENT)]),
            pso(3),
        ];
        assert!(keep_clamped(pending.clone(), &[clamp]).is_err());

        let mut list = pending;
        list.push(end);
        let mut expected = list.clone();
        expected.extend([
            barriers(&[moved(7, INDIRECT_ARGUMENT, COPY_SOURCE)]),
            Cmd::CopyBuffer {
                dst: RESULTS,
                dst_at: 256,
                src: 7,
                src_at: 0,
                len: 16,
            },
            barriers(&[moved(7, COPY_SOURCE, INDIRECT_ARGUMENT)]),
        ]);
        assert_eq!(keep_clamped(list.clone(), &[clamp]).unwrap(), expected);
        let next = moved(7, INDIRECT_ARGUMENT, UNORDERED_ACCESS);
        if let Some(Cmd::Barriers { all }) = list.last_mut() {
            all.push(next.clone());
        }
        expected.push(barriers(&[next]));
        assert_eq!(keep_clamped(list, &[clamp]).unwrap(), expected);
    }

    #[test]
    fn clamps_are_found_kept_and_skipped() {
        let clamp = |scratch, stride, records| {
            vec![
                barriers(&[uav(0), moved(scratch, 0, 8)]),
                pso(9),
                Cmd::Constants {
                    graphics: false,
                    param: 0,
                    offset: 0,
                    values: vec![10, stride, records, 0, 0, 0],
                },
                Cmd::RootView {
                    graphics: false,
                    kind: 3,
                    param: 3,
                    va: Va::At {
                        res: scratch,
                        offset: 0,
                    },
                },
                go(),
                barriers(&[uav(0), moved(scratch, 8, 0x200)]),
            ]
        };
        let run = |args, at| Cmd::Indirect {
            signature: 1,
            most: 1,
            args,
            at,
            count: 0,
            count_at: 0,
        };
        let mut list = clamp(5, 12, 2);
        list.extend([pso(1), run(5, 12), run(5, 0), run(6, 0)]);
        list.extend(clamp(5, 12, 100));
        list.extend([pso(1), run(5, 24), barriers(&[moved(5, 0x200, 0)])]);
        let mut next = 0;
        let found = find_clamps(&list, &HashSet::from([9]), &mut next);
        assert_eq!(
            found
                .iter()
                .map(|c| (c.scratch, c.bytes, c.result))
                .collect::<Vec<_>>(),
            [(5, 24, 0), (5, 1200, 256)]
        );
        assert_eq!(next, 256 + 1280);
        let kept = keep_clamped(list.clone(), &found).unwrap();
        assert_eq!(kept.len(), list.len() + 6);
        assert_eq!(
            kept[7],
            Cmd::CopyBuffer {
                dst: RESULTS,
                dst_at: 0,
                src: 5,
                src_at: 0,
                len: 24
            }
        );
        assert_eq!(
            kept.iter()
                .filter(|c| matches!(c, Cmd::CopyBuffer { .. }))
                .count(),
            2
        );
        let skipped = skip_clamps(list, &found);
        assert!(
            !skipped
                .iter()
                .any(|c| matches!(c, Cmd::Dispatch { .. } | Cmd::Barriers { .. }))
        );
        let runs: Vec<(u32, u64)> = skipped
            .iter()
            .filter_map(|c| {
                if let Cmd::Indirect { args, at, .. } = c {
                    Some((*args, *at))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            runs,
            [(RESULTS, 12), (RESULTS, 0), (6, 0), (RESULTS, 256 + 24)]
        );

        // A split dispatch reads both records written by one clamp.
        let mut wide = clamp(5, 12, 1);
        let Cmd::Constants { values, .. } = &mut wide[2] else { unreachable!() };
        values[0] = 2;
        values[4] = crate::indirect::SPLIT_FLAG;
        wide.extend([pso(1), run(5, 0), run(5, 12)]);
        let psos = HashSet::from([9]);
        let mut next = 0;
        let found = find_clamps(&wide, &psos, &mut next);
        assert!(found[0].split);
        assert_eq!(found[0].bytes, 24);
        let kept = keep_clamped(wide.clone(), &found).unwrap();
        assert!(kept.iter().any(|c| matches!(c, Cmd::CopyBuffer { len: 24, .. })));
        let skipped = skip_clamps(wide.clone(), &found);
        assert!(matches!(&skipped[skipped.len() - 2..], [
            Cmd::Indirect { args: RESULTS, at: 0, .. },
            Cmd::Indirect { args: RESULTS, at: 12, .. },
        ]));
        let mut jobs = Vec::new();
        let (batched, status) = batch_clamps(wide.clone(), &psos, &HashSet::new(), 8, true, &mut jobs);
        assert_eq!(batched, wide);
        assert_eq!(status.split_lists, 1);
        assert!(jobs.is_empty());
    }

    #[test]
    fn clamps_are_batched() {
        use crate::indirect::batch::job;
        let clamp = |kind, offset, records, source| {
            let view = |param, res| Cmd::RootView {
                graphics: false,
                kind: 2,
                param,
                va: Va::At { res, offset: 0 },
            };
            vec![
                barriers(&[uav(0), moved(5, 0x200, 8)]),
                Cmd::RootSignature {
                    graphics: false,
                    root: 8,
                },
                pso(9),
                Cmd::Constants {
                    graphics: false,
                    param: 0,
                    offset: 0,
                    values: vec![kind, 32, records, offset, 0, 0],
                },
                view(1, source),
                view(2, source),
                view(3, 5),
                view(4, 6),
                go(),
                barriers(&[uav(0), moved(5, 8, 0x200)]),
            ]
        };
        let run = |at| Cmd::Indirect {
            signature: 1,
            most: 1,
            args: 5,
            at,
            count: 0,
            count_at: 0,
        };
        // A dispatch, two indirect ones with a wait of the title's between
        // them, then draws: a window of two and another buffer's.
        let mut list = vec![pso(1), go()];
        list.extend(clamp(2, 0, 1, 70));
        list.extend([pso(1), run(0)]);
        list.extend(clamp(2, 64, 1, 70));
        list.extend([pso(1), run(0), barriers(&[uav(0)])]);
        list.extend(clamp(2, 64, 1, 70));
        list.extend([pso(1), run(0)]);
        list.extend(clamp(10, 128, 2, 70));
        list.extend([pso(2), run(0), run(32), run(32)]);
        list.extend(clamp(10, 256, 1, 71));
        list.extend([pso(2), run(0)]);
        let (clamps, compute) = (HashSet::from([9]), HashSet::from([1]));
        let table = 16 + 16 * 2048;
        for (careful, batches) in [(false, 3), (true, 4)] {
            let mut jobs = Vec::new();
            let (out, done) = batch_clamps(list.clone(), &clamps, &compute, 99, careful, &mut jobs);
            assert_eq!((done.clamps, done.batches, done.jobs), (5, batches, 6), "careful {careful}");
            assert_eq!(jobs.len(), table * batches as usize);
            let passes = out.iter().filter(|c| matches!(c, Cmd::Pipeline { pso: BATCH })).count();
            assert_eq!(passes, batches as usize);
            // Nothing of the clamps is left; the title's wait is.
            assert!(!out.contains(&pso(9)) && out.contains(&barriers(&[uav(0)])));
            let names_5 = |c: &Cmd| matches!(c, Cmd::Barriers { all } if all.iter().any(|b| matches!(b, Barrier::Transition { res: 5, .. })));
            assert!(!out.iter().any(names_5));
            let places: Vec<u64> = out
                .iter()
                .filter_map(|c| match c {
                    Cmd::Indirect { args: 99, at, .. } => Some(*at),
                    _ => None,
                })
                .collect();
            assert_eq!(places, [0, 32, 64, 96, 128, 128, 160]);
            // The last table: two records, one read twice, then one of the
            // other buffer.
            let word = |i: usize| {
                let at = jobs.len() - table + 4 * i;
                u32::from_le_bytes(jobs[at..at + 4].try_into().unwrap())
            };
            assert_eq!(word(0), 3);
            let all: Vec<u32> = (4..16).map(word).collect();
            assert_eq!(
                all,
                [
                    [job(0, 10, 1), 128, 96, 0],
                    [job(0, 10, 2), 160, 128, 0],
                    [job(1, 10, 1), 256, 160, 0]
                ]
                .concat()
            );
            let sources: Vec<u32> = out
                .iter()
                .filter_map(|c| match c {
                    Cmd::RootView { param: 1, va: Va::At { res, .. }, .. } => Some(*res),
                    _ => None,
                })
                .collect();
            assert_eq!(sources.last(), Some(&71));
            // It ends common, as it began.
            assert_eq!(out.last(), Some(&barriers(&[moved(99, 0x200, 0)])));
        }
        // A list without clamps is left as it is.
        let plain = vec![pso(1), go(), barriers(&[uav(0)])];
        let (out, done) = batch_clamps(plain.clone(), &clamps, &compute, 99, false, &mut Vec::new());
        assert_eq!((out, done), (plain, Batched::default()));
    }
}
