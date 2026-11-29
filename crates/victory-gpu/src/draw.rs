//! Draws on the host GPU (decision 0007, step 3). A list keeps the state
//! the title sets for its draws (pipeline, descriptor heaps, root
//! arguments, vertex and index buffers, targets); each draw then brings the
//! host list up to date: the host pipeline and our root signature, the
//! user data the translated shaders read, the host copies of the buffers
//! and descriptors they read, and the states of the textures involved.
//! State the host keeps across draws (viewports, scissors, blend factor,
//! stencil reference, topology, targets) is set on the host list as the
//! title sets it.

use std::sync::atomic::{AtomicU64, Ordering};

use victory_shader::resource::RootIndexedView;
use victory_shader::{ResourceType, RootType, UsedResource};

use crate::descriptor::View;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;

/// The tables of `crate::tablesrest` (`VICTORY_TABLES_REST`).
mod rest;

/// Shader interface metadata shared by every pipeline variant and draw.
pub(crate) struct TablePlan {
    /// Without the constant buffers the translation reads through root views
    /// ([`TablePlan::rooted`]): a table of it is its views.
    rooted: bool,
    groups: Vec<TableGroup>,
    // Direct entries can interleave slots. Preserve their declaration order
    // when recording resource reads, writes, and transitions.
    direct: Vec<(usize, usize)>,
}

struct TableGroup {
    slot: u8,
    has_cbv: bool,
    has_uav: bool,
    max_dword: u32,
    entries: Vec<UsedResource>,
    indexed: Vec<RootIndexedView>,
    // Descriptor number -> first declaration, matching the bind-time search.
    by_descriptor: Vec<(u32, usize)>,
}

impl TablePlan {
    pub(crate) fn new(used: &[UsedResource], indexed: &[RootIndexedView]) -> Self {
        let mut slots: Vec<_> = used
            .iter()
            .filter(|u| u.root == RootType::Table)
            .map(|u| u.slot)
            .collect();
        slots.sort_unstable();
        slots.dedup();
        let mut groups: Vec<_> = slots
            .iter()
            .map(|&slot| TableGroup {
                slot,
                has_cbv: false,
                has_uav: false,
                max_dword: 0,
                entries: Vec::new(),
                by_descriptor: Vec::new(),
                indexed: indexed.iter().filter(|v| v.table_slot == slot).copied().collect(),
            })
            .collect();
        let mut direct = Vec::new();
        for &u in used.iter().filter(|u| u.root == RootType::Table) {
            let i = slots
                .binary_search(&u.slot)
                .expect("table slot collected from these declarations");
            let group = &mut groups[i];
            group.has_cbv |= u.kind == ResourceType::Cbv;
            group.has_uav |= u.kind == ResourceType::Uav;
            group.max_dword = group.max_dword.max(u.table_offset_dwords);
            direct.push((i, group.entries.len()));
            group
                .by_descriptor
                .push((u.table_offset_dwords / 8, group.entries.len()));
            group.entries.push(u);
        }
        for group in &mut groups {
            group.by_descriptor.sort_unstable();
            group.by_descriptor.dedup_by_key(|item| item.0);
        }
        Self { rooted: false, groups, direct }
    }

    /// [`TablePlan::new`] for a translation with tables' constant buffers as
    /// root views (`crate::rootcb`): without the constant buffers of every
    /// table but those in `heap` (root parameters of tables with a constant
    /// buffer the shader still reads through the view heap, which are gone
    /// through as before, constant buffers and all).
    pub(crate) fn rooted(used: &[UsedResource], indexed: &[RootIndexedView], heap: &[u8]) -> Self {
        let views: Vec<UsedResource> = used
            .iter()
            .filter(|u| !(u.root == RootType::Table && u.kind == ResourceType::Cbv && !heap.contains(&u.slot)))
            .copied()
            .collect();
        Self { rooted: true, ..Self::new(&views, indexed) }
    }
}

impl TableGroup {
    fn entry(&self, descriptor: u32) -> Option<&UsedResource> {
        let i = self
            .by_descriptor
            .binary_search_by_key(&descriptor, |item| item.0)
            .ok()?;
        Some(&self.entries[self.by_descriptor[i].1])
    }

    fn needs_snapshot(&self, heap: &crate::descriptor::Heap, host_count: u32, table: u64) -> bool {
        let index_at = |dword: u32| {
            table
                .checked_add(u64::from(dword) * 4)
                .and_then(|end| heap.index(end))
        };
        match index_at(self.max_dword) {
            Some(i) => i >= host_count,
            None => self
                .entries
                .iter()
                .any(|u| index_at(u.table_offset_dwords).is_some_and(|i| i >= host_count)),
        }
    }
}

/// A root argument as the title set it.
#[derive(Debug, Clone, Default)]
enum Root {
    #[default]
    None,
    /// A descriptor table's first descriptor (an address in a heap).
    Table(u64),
    Constants(Vec<u32>),
    /// A root view's GPU address.
    View(u64),
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct VertexView {
    address: u64,
    size: u32,
    stride: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IndexView {
    address: u64,
    size: u32,
    format: u32,
}

/// Host states of a depth target, and of a texture shaders read.
const DEPTH_WRITE: u32 = 0x10;
const DEPTH_READ: u32 = 0x20;
const SHADER_RESOURCE: u32 = 0x40 | 0x80;

thread_local! {
    /// While a draw is prepared (`State::bind`, then its targets' states):
    /// the depth target the draw only tests (0: none, or one it writes),
    /// and whether a view its shaders read is of that same texture.
    static TESTED_DEPTH: std::cell::Cell<(usize, bool)> =
        const { std::cell::Cell::new((0, false)) };
    /// While a stage's tables are walked (`State::tables`): whether that
    /// stage's shader can store to buffers (`Translated::stores`).
    static STORES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// While `State::early_textures` runs the texture pass: the
    /// milliseconds and the bytes that run may take, in place of the
    /// pass's own per frame.
    static PASS_BUDGET: std::cell::Cell<Option<(u64, u64, bool)>> = const { std::cell::Cell::new(None) };
}

/// The milliseconds of every frame the pass that uploads textures picked
/// by index takes before a shader that picks by index has asked for it
/// (`VICTORY_EARLY_TEXTURES_MS`, 12; 0: never, as before), and the
/// milliseconds it may take just before a draw of the title's decoration
/// bake (`VICTORY_BAKE_TEXTURES_MS`, 1500; 0: nothing special).
///
/// The pass ran only from the first world frame on, where it met some
/// 24,000 slots at once and needed 60-80 frames for them. The title bakes
/// its characters' skin and decorations into textures of its own while it
/// loads, 159-1,165 frames before that (runs 156-174), with a pixel shader
/// that picks its sources by index: whatever was not on the card then was
/// baked as nothing, once, for the run. On the console a texture is there
/// when its bytes are.
fn early_budgets() -> (u64, u64) {
    static MS: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    *MS.get_or_init(|| {
        let ms = |name: &str, default: u64| {
            std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default)
        };
        (ms("VICTORY_EARLY_TEXTURES_MS", 12), ms("VICTORY_BAKE_TEXTURES_MS", 1500))
    })
}

/// Whether the constant buffers of fresh tables that lie in a copy in the
/// card's memory (256-byte aligned there, the view's bytes inside the title
/// buffer) are bound to that copy instead of being filled into the list's
/// upload memory from title memory at the submission
/// (`VICTORY_CARD_CONSTANTS=1`; off by default here).
///
/// Ported from Steenax6 `09af101a8` (theinkbit/victory-lot9-next
/// `ffd04e130`; on an RTX 4070, Series S profile, 10.7 -> 11.1 frames a
/// second, realblastex/flamingo run 41). There the fill read title memory
/// behind every flight; in this tree a fill is a step the card may do
/// (`VICTORY_CARD_STEPS`), and the copy's range becomes a refresh step
/// instead, so which is cheaper here is for a run to say: off until then.
/// What the draw sees changes in one way: what earlier lists of the frame
/// wrote to that buffer on the card, as the console would show it.
fn card_constants() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_CARD_CONSTANTS").is_some_and(|v| v == "1"))
}

/// Since the last frame line: constant views of fresh tables bound to a copy
/// in the card's memory ([`card_constants`]).
pub(crate) static CARD_CONSTANTS: AtomicU64 = AtomicU64::new(0);

/// Whether a constant view of `size` bytes at `gpu` of a copy, `left` bytes
/// before the title buffer ends, can be bound there: a constant view starts
/// on 256 bytes and reads its size rounded up to 256 (at most 64 KiB).
fn card_constant_fits(gpu: u64, left: u64, size: u32) -> bool {
    size > 0 && gpu.is_multiple_of(256) && u64::from(size.min(64 << 10).next_multiple_of(256)) <= left
}

#[cfg(test)]
#[test]
fn card_constants_fit_only_aligned_and_inside() {
    assert!(card_constant_fits(0x1000, 0x100, 0x100));
    assert!(card_constant_fits(0x1000, 0x100, 0xf0));
    assert!(!card_constant_fits(0x1040, 0x1000, 0x100));
    assert!(!card_constant_fits(0x1000, 0xff, 0x40));
    assert!(!card_constant_fits(0x1000, 0x1000, 0));
    assert!(card_constant_fits(0x1000, 64 << 10, 128 << 10));
}

/// Whether a draw of the title's bake finds the textures it picks by index
/// as title memory has them at that moment (`VICTORY_BAKE_EXACT=0`: as the
/// pass leaves them, as before). The pass looks at a slot whose memory was
/// written or mapped a frame or two later, by when the rest of it has
/// landed, and at one uploaded whole a few frames later again, for a title
/// that fills memory unnoticed: a bake in between took the bytes from before
/// (another texture's), and what it bakes stays: coloured specks all over
/// the waitress's face for the whole diner scene (run n01), none in other
/// runs. So the pass ahead of a bake takes those slots too, and its uploads
/// wait for title memory that is being remapped (`crate::texture` `BAKING`).
fn bake_exact() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_BAKE_EXACT").is_none_or(|v| v != "0"))
}

/// Whether a texture found changed with nothing to tell of it is looked at
/// again in the next frame (`VICTORY_RECHECK_SOON=0`: after four, as
/// before).
fn recheck_soon() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_RECHECK_SOON").is_none_or(|v| v != "0"))
}

/// Frames ahead the pass before a bake takes slots from that are due only
/// then ([`bake_exact`]): those of notices (1 and 2), and the first looks
/// again ([`RECHECK_FRAMES`]), these at the frame's first bake alone (a
/// look reads 48 KiB, and a frame bakes up to sixteen times).
const BAKE_AHEAD: [u64; 2] = [12, 2];

/// What [`crate::descriptor::host::HostHeap::texture_news`] said when the
/// pass before a bake last served all there was, plus one (0: it did not):
/// until something is new, the next bakes of the frame need no pass.
static BAKE_SERVED: AtomicU64 = AtomicU64::new(0);

/// The pixel shaders of the title's decoration bake (the title:
/// `PS_BakeDecorations_*`), by the first 16 hex digits of their hash as the
/// frame listings print it. They draw into a 256x256 corner of 2048x2048
/// targets and name no texture in a table.
const BAKE_PIXEL_SHADERS: [&str; 4] =
    ["c0a7fe77b1862e10", "0d1575a396dfe513", "b7cfd8dda91ebb6b", "280967ad158cee0b"];

/// Since the start: early runs of the texture pass, and those of them
/// made for a bake draw.
pub(crate) static EARLY_TEXTURE_PASSES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether a buffer range a shader names through an unordered access view
/// is given to shaders as written (snapshot before the submission, compare
/// and write back after) only if that shader's code can store to buffers.
/// The title binds buffers its shaders only read through such views, and
/// every range declared costs a snapshot and a compare of its bytes: 3.97
/// GB a frame in 31 submissions, 0.49 s of snapshots and 0.28 s of
/// comparing (run 28). On by default; `VICTORY_WRITE_SKIP=0` declares
/// every such range, as before.
fn write_skip() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WRITE_SKIP").is_none_or(|v| v != "0"))
}

/// A run of indirect records clamped in one pass ([`windows`]): the host
/// copy they came from (its number), their kind and stride, the offset of
/// the first in that copy, how many, and the list's scratch buffer that
/// holds them clamped, record `i` at `i * step`.
#[derive(Clone)]
struct Window {
    copy: u64,
    kind: u32,
    stride: u32,
    /// How far apart the records are in the copy, and in the scratch
    /// buffer: what the title walks them by ([`windows`]).
    step: u32,
    base: u64,
    records: u32,
    scratch: ID3D12Resource,
}

/// The most records clamped in one pass ([`windows`]).
const WINDOW_MOST: u64 = 64;

/// Whether indirect draws that read record after record of one argument
/// buffer are clamped a window at a time (`VICTORY_INDIRECT_WINDOW=1`; off
/// by default).
///
/// The title issues its mesh draws one record per call, each from the next
/// slot of the same argument buffer: 3,460 a frame in gameplay, and before
/// each our clamp ran as a compute dispatch of its own between two waits,
/// so the card went from drawing to compute and back for every record. In
/// the timing run of the lit scene (run 79) a shadow draw of next to
/// nothing cost 14-16 microseconds, 4,126 records a frame.
///
/// With the switch, when a draw asks for a record a short step after the
/// one drawn before, the clamp takes that record and the ones that step
/// apart after it (16, then twice as many each time, [`WINDOW_MOST`] at
/// most, never past the buffer) into
/// the list's scratch buffer in one pass, and the draws that follow read
/// their record there with no pass of ours and no barrier (the scratch
/// buffer stays readable as arguments until the next clamp), until one of
/// these: a compute
/// dispatch, a direct draw, an indirect call with a count buffer or more
/// than one record, a draw whose shaders can store to buffers, a record
/// outside the window, another host list.
///
/// The step is the one the title is seen to take, not the stride its
/// command signature names: it draws one record a call, for which the
/// stride means nothing, and the title names 12 bytes (the three
/// words of a mesh dispatch) for records it keeps 32 bytes apart (2,173 of
/// a frame's 3,349 mesh records in run 87's listed frame; 283 are 16
/// apart, which ends a window). Walked by the named stride the window
/// never opened: run 87, with the switch, still clamped 5,068 records a
/// frame one at a time.
///
/// What it costs the guard against garbage records: nothing against a
/// hang (every record is bounded as before and charged to the list's
/// budget as before), but the budget is charged when a window is clamped,
/// so also for records of the window's tail that are never drawn. Those
/// hold garbage in this title (slots of all ones: run 93 spent lists'
/// budgets on them and emptied the draws after), so in a window a record
/// that asks for more than can run is left empty and charges nothing
/// (`crate::indirect::bound_ahead`); a tail record that looks real is
/// charged what it asks, a few thousand of 2^27. And arguments the title's CPU side changes are seen as
/// before, at the next submission.
fn windows() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_INDIRECT_WINDOW").is_some_and(|v| v == "1"))
}

/// Whether indirect executions of one record are clamped in batches
/// (`crate::indirect::batch`; `VICTORY_INDIRECT_BATCH=0`: each on its own,
/// or in windows ([`windows`])).
///
/// A frame of gameplay has 4,809 indirect executions (a capture: 3,523 mesh
/// draws, 948 dispatches, 338 draws), and with the windows still 2,355
/// clamps: each a dispatch between two full waits, with the scratch buffer
/// moved twice. The replayed frame's 84.6 ms are 75.3 ms with the clamps in
/// 133 passes, and 77.7 ms in the 980 of this.
///
/// A batch is opened by the first execution after a point where arguments
/// may have changed, and all executions up to the next such point read
/// theirs from it, each exactly the record it asks for (windows guess which
/// are next, and clamp what they do not know). Arguments in buffers change
/// by dispatches and by draws whose shaders store to buffers; those end the
/// batch, so the record an execution reads is clamped after all that was
/// recorded before it, and the pass waits for all of it, exactly as the
/// clamp of its own did. Between two executions of a batch is no wait of
/// ours: there is nothing between them to wait for but draws that store to
/// no buffer.
///
/// `VICTORY_INDIRECT_BATCH=2`: a dispatch does not end the batch before the
/// title waits for it (a barrier, or a pipeline sync) or draws: what a
/// dispatch writes is not there for a later command without a wait, and
/// dispatches the title runs side by side (its tile classes, up to 92 at a
/// time) are not held up by waits of ours. Off: whether the title has ways
/// to wait that do not pass through its lists' methods is not known.
fn batches() -> u8 {
    static ON: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("VICTORY_INDIRECT_BATCH").as_deref() {
        Ok("0") => 0,
        Ok("2") => 2,
        _ => 1,
    })
}

/// The records clamped by the pass opened last ([`batches`]).
struct Batch {
    table: crate::indirect::batch::Table,
    scratch: ID3D12Resource,
    /// Dispatches since, which may have written arguments
    /// (`VICTORY_INDIRECT_BATCH=2`).
    wrote: bool,
}

/// The host copies arguments were read from last: what a batch opens with,
/// as the executions after the first may read theirs from another one.
static ARGUMENT_COPIES: std::sync::Mutex<Vec<std::sync::Weak<crate::shadow::Shadow>>> = std::sync::Mutex::new(Vec::new());

/// [`ARGUMENT_COPIES`] that live, and `first` put in front of them.
fn argument_copies(first: &std::sync::Arc<crate::shadow::Shadow>) -> Vec<(u64, ID3D12Resource)> {
    let mut copies = ARGUMENT_COPIES.lock().unwrap_or_else(|e| e.into_inner());
    let live: Vec<_> = copies.iter().filter_map(std::sync::Weak::upgrade).filter(|s| s.id() != first.id()).collect();
    *copies = std::iter::once(first)
        .chain(&live)
        .take(crate::indirect::batch::SOURCES)
        .map(std::sync::Arc::downgrade)
        .collect();
    live.iter().map(|s| (s.id(), s.buffer.clone())).collect()
}

/// What one title list has set, and what its host list was last given.
#[derive(Default)]
pub(crate) struct State {
    pipeline: usize,
    /// View heap, sampler heap.
    heaps: [usize; 2],
    graphics: Vec<Root>,
    compute: Vec<Root>,
    vertex: [VertexView; 32],
    index: IndexView,
    /// Bound render target and depth resources, for their host states.
    targets: Vec<usize>,
    depth: usize,
    /// The host state the bound depth view needs ([`depth_state`]).
    depth_state: u32,
    /// The title's primitive topology (the host's may differ).
    topology: u32,
    /// What the title set that goes straight onto the host list, kept for
    /// the host list that continues this one after a cut ([`State::replay`]):
    /// whether a topology was set, the render target and depth handles, the
    /// viewports, the scissors, the blend factor and the stencil reference.
    topology_set: bool,
    target_handles: Vec<u64>,
    depth_handle: u64,
    targets_set: bool,
    /// The render target views and the depth view the host list has, once
    /// it has any ([`State::set_targets`]): per view the host texture (0:
    /// a null view) and what its descriptor says.
    host_targets: Option<(Vec<TargetKey>, Option<TargetKey>)>,
    viewports: Vec<D3D12_VIEWPORT>,
    scissors: Vec<RECT>,
    blend: Option<[f32; 4]>,
    stencil: Option<u32>,
    depth_bounds: Option<[f32; 2]>,
    /// The indirect records clamped last, if later draws may still read
    /// them ([`windows`]).
    window: Option<Window>,
    /// The records clamped in a batch, if later executions may still read
    /// them ([`batches`]).
    batch: Option<Batch>,
    /// The user data bound last, of the last stage that has some (for the
    /// report of a removed device, `crate::host::indirects`).
    #[cfg(feature = "diagnostics")]
    user: Vec<u32>,
    /// The tables the last bind made afresh for a program the stand-in for
    /// the indirect light follows (`crate::ambient`): root parameter, bytes
    /// into the view heap.
    ambient_tables: Vec<(u8, u32)>,
    /// The indirect execution recorded last, if it ran and nothing was
    /// recorded after it (`crate::indirectcall`'s repeat).
    indirect_last: Option<crate::indirectcall::Key>,
    /// What the host list has: pipeline, root signature, heaps.
    host_pipeline: usize,
    /// Graphics, compute.
    host_roots: [usize; 2],
    host_heaps: [usize; 2],
    host_heaps_set: bool,
    /// Tables made afresh in this list: (table, slot count, contents) → first
    /// dynamic slot.
    fresh_tables: std::collections::HashMap<(u64, u32, u64), FreshTable, std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    /// The dynamic slots the list holds: title heap, first, count; given
    /// back when the list has run, is reset or released.
    dynamic: Vec<(usize, u32, u32)>,
    /// Root SRVs bound as one-view tables in this list: (title heap, title
    /// address; 0 for none) → dynamic slot, and the host copy the slot
    /// shows: later draws of the list bring that one up to date, whatever
    /// copy the address would find by then (`shadow.rs` `tails`).
    root_srv_slots: std::collections::HashMap<(usize, u64), RootSlot>,
    /// Root UAVs bound as one-view tables in this list, likewise.
    root_uav_slots: std::collections::HashMap<(usize, u64), RootSlot>,
    /// The list ran and its dynamic slots were given back.
    tables_gone: bool,
    /// This recording, for [`crate::descriptor::host::HostHeap::make_listed`]
    /// (0: it has none yet).
    recording: u64,
    /// The title's own slots this list has for itself until it has run
    /// ([`State::table_in_place`]): (title heap, slot) → the constant buffer
    /// record the slot shows a copy of.
    in_place: std::collections::HashMap<(usize, u32), u64, std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    /// The views this list made readable for tables it reads in place
    /// ([`readable_once`]).
    ready_views: ReadyViews,
    /// The tables of the title's own slots this list has read
    /// ([`own_tables_once`]).
    own_tables: OwnTables,
    /// The views of tables this list went through (`crate::listcost`).
    known: crate::listcost::Known,
    /// The tables of the title's own slots it went through that hold no
    /// texture view (`crate::listcost::buffer_tables_on`).
    buffer_tables: crate::listcost::BufferTables<Reader>,
    /// The tables of the title's own slots it brought up to date, by their
    /// views as the title's fill noted them (`crate::tablefill`).
    by_views: crate::tablefill::ByViews<Reader>,
    /// The dynamic slots of tables made in one go
    /// (`crate::descriptor::host::table_batch`): title heap, first, count;
    /// made to read nothing when they are given back.
    batched: Vec<(usize, u32, u32)>,
    /// What the views in those slots show, held for the list until then.
    held: Vec<ID3D12Resource>,
    /// The tables of views of constant buffers made in this list
    /// ([`State::table_constants_rest`]): by which registers and what they
    /// show at which epoch of the list, the first dynamic slot.
    rest_tables: std::collections::HashMap<u64, u32, std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    /// What the host list was last given (`crate::samestate`).
    given: crate::samestate::Given,
    /// What the host list was given, for the split's counts of values given
    /// again (`crate::bindsplit`).
    seen: crate::bindsplit::Seen,
    /// Each stage's last walk of its tables in this recording, by the
    /// stage's place in its pipeline (`crate::bindsplit`: taken again while
    /// nothing it depends on changed), and the stages that could be taken
    /// again so far (for the check's sample).
    walked: [Option<crate::bindsplit::Walked>; 6],
    could_take: u64,
    /// Under `VICTORY_TITLE_ROOTS=1`: what the host list has of the parameters of the fixed
    /// root signature it has (`crate::rootlayout::Sent`), graphics and compute.
    sent: [crate::rootlayout::Sent; 2],
    /// The host list has a sampler heap holding the fixed layouts' heap samplers: the host
    /// heap of the title's, or ours (`crate::rootlayout::own_sampler_heap`).
    own_samplers: bool,
    /// The root layout this list's draws take ([`State::host`]), decided at the first look-up
    /// after the title reset the list: 0 not yet, 1 today's, 2 the fixed one.
    form: std::sync::atomic::AtomicU8,
    /// `VICTORY_TITLE_ROOTS_CBV_PLACE`: the host buffer in place the host list's last raw view
    /// of a table's constant buffer lay in ([`State::table_constant`]): the title memory it is
    /// of (start, length) and the card's address of its start; a length of 0: none yet. The
    /// host list keeps that buffer, so a view in the same memory is an address worked out, with
    /// no look-up and nothing more to keep.
    placed_in: [AtomicU64; 3],
    /// The runs of tables bound by a copy (`crate::bindholders`): what their
    /// slots show is held by them until the list's slots are given back.
    runs: Vec<std::sync::Arc<crate::bindholders::Run>>,
    /// The title's slots of texture views read through such runs that were
    /// taken out of the queue of textures picked by index in this recording.
    run_tabled: std::collections::HashSet<(usize, u32), std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    /// Tables bound by a run in this list: (table, slots) -> the run and the
    /// first dynamic slot it was copied to (bound there again).
    run_slots: std::collections::HashMap<(u64, u32), (usize, u32), std::hash::BuildHasherDefault<crate::host::AddressHash>>,
    /// The run last looked up for a table's constant buffers
    /// ([`State::constant_from_run`]): the table, the frame and
    /// `crate::bindholders::runs_replaced` then, the run if it has one.
    constant_run: std::cell::RefCell<Option<(u64, u64, u64, Option<std::sync::Arc<crate::bindholders::Run>>)>>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.release_dynamic_slots();
    }
}

impl State {
    pub(crate) fn reserve_dynamic(
        &mut self,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        count: u32,
    ) -> Option<u32> {
        let first = host.dynamic(count)?;
        self.dynamic.push((std::ptr::from_ref(heap) as usize, first, count));
        Some(first)
    }

    /// Release the GPU's descriptor slots while keeping the list's other state alive.
    pub(crate) fn release_dynamic_slots(&mut self) {
        if self.recording != 0 && crate::tablecensus::on() {
            crate::tablecensus::list_done(self.recording);
        }
        // (The offsets of tables walked before name slots given back now.)
        self.walked = Default::default();
        for (heap, first, count) in self.dynamic.drain(..) {
            crate::descriptor::release_dynamic(heap, first, count);
        }
        // Tables made in one go: their slots read nothing from here on, and
        // only then is what they showed let go.
        for (heap, first, count) in self.batched.drain(..) {
            crate::descriptor::release_dynamic_nulled(heap, first, count);
        }
        for held in self.held.drain(..) {
            crate::host::retire_resource(held);
        }
        // (What runs show is let go by the host's rule when the last one goes.)
        self.runs.clear();
        self.run_tabled.clear();
        self.run_slots.clear();
        // The title's own slots it had for itself: another list's to take.
        if !self.in_place.is_empty() {
            let list = claimer(self.recording);
            let mut slots: Vec<(usize, u32)> = self.in_place.drain().map(|(slot, _)| slot).collect();
            slots.sort_unstable();
            for of_heap in slots.chunk_by(|a, b| a.0 == b.0) {
                let indices: Vec<u32> = of_heap.iter().map(|s| s.1).collect();
                crate::descriptor::release_claims(of_heap[0].0, list, &indices);
            }
        }
    }

    /// The list's submission has run (submissions are waited for): the
    /// dynamic slots its tables were made in are given back, not kept
    /// until the title resets the list. A frame of the opening cutscene
    /// asks for 12,500 tables; held until the resets they ran the 131,072
    /// slots out, and up to 4,900 draws a frame went without their tables.
    /// shortcut: a list the title runs a second time without a reset then
    /// reads slots others may have taken (logged once).
    pub(crate) fn tables_done(&mut self) {
        if self.tables_gone && self.dynamic.is_empty() && self.in_place.is_empty() && self.batched.is_empty() {
            return;
        }
        if self.tables_gone {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!("a list ran again after its descriptor tables were given back"));
        }
        self.release_dynamic_slots();
        self.fresh_tables.clear();
        self.rest_tables.clear();
        self.ready_views.clear();
        self.own_tables.0.clear();
        self.known.clear();
        self.buffer_tables.clear();
        self.by_views.clear();
        self.recording = 0;
        self.root_srv_slots.clear();
        self.root_uav_slots.clear();
        self.tables_gone = true;
    }
}

/// An experiment on the title's scissor rectangles (`VICTORY_SCISSOR_TEST=full`):
/// they are all widened to the whole target. The title's room at
/// the start of the prologue lost its walls in five runs of seven, and in
/// those runs the player's body and the world outside were cut by one
/// rectangle around the window (run 85, frame 2046): one run with this on
/// says whether the walls are drawn and cut away by such a rectangle, or
/// not drawn at all. Off by default: a rectangle the title sets is part of
/// its picture.
fn scissor_test() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_SCISSOR_TEST").as_deref() == Ok("full"))
}

/// An experiment on mesh draws (`VICTORY_MESH_TEST`): 1 for `skip` (none
/// is issued), 2 for `scissor` (each runs its shaders but rasterises one
/// pixel), 0 otherwise. It tells a card hung by a mesh shader from one hung
/// by what the shader's triangles cover.
fn mesh_test() -> u8 {
    static ON: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("VICTORY_MESH_TEST").as_deref() {
        Ok("skip") => 1,
        Ok("scissor") => 2,
        _ => 0,
    })
}

/// `VICTORY_MESH_TEST=keep:<hex digits>[:<hex digits>]`: only the mesh
/// draws whose mesh shader's hash ends in one of the first digits (and
/// whose digit before it is one of the second, if given) are issued: a
/// search for the shaders that stop the card.
fn mesh_kept(pipeline: usize) -> bool {
    static KEEP: std::sync::OnceLock<Option<(String, String)>> = std::sync::OnceLock::new();
    let Some((last, before)) = KEEP.get_or_init(|| {
        let value = std::env::var("VICTORY_MESH_TEST").ok()?;
        let mut parts = value.strip_prefix("keep:")?.split(':');
        Some((parts.next()?.to_owned(), parts.next().unwrap_or("").to_owned()))
    }) else {
        return true;
    };
    let Some(p) = crate::pipeline::host_pipeline(pipeline as This) else {
        return true;
    };
    let Some(at) = p.name.find("mesh ") else {
        return true;
    };
    let hash = p.name[at + 5..].as_bytes();
    if hash.len() < 16 {
        return true;
    }
    last.as_bytes().contains(&hash[15]) && (before.is_empty() || before.as_bytes().contains(&hash[14]))
}

/// Draws recorded on the host GPU since the last frame line.
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// Draws run on the host so far.
pub(crate) fn drawn() -> u64 {
    DRAWN.load(Ordering::Relaxed)
}

/// The draws traced since the last present (diagnostics builds, with
/// debug logging for this module): logged when the frame comes out black.
#[cfg(feature = "diagnostics")]
static FRAME: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The draws traced since the last call.
#[cfg(feature = "diagnostics")]
pub(crate) fn take_frame() -> Vec<String> {
    std::mem::take(&mut *FRAME.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The draws dropped since [`take_dropped`].
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn dropped_now() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

/// Draws, mesh dispatches and dispatches recorded but not run on the host
/// (no host pipeline) since the last call.
pub(crate) fn take_dropped() -> u64 {
    DROPPED.swap(0, Ordering::Relaxed)
}
/// A root SRV's dynamic slot in a list, and the host copy it shows.
type RootSlot = (u32, Option<std::sync::Arc<crate::shadow::Shadow>>);

/// Buffer views of the heap whose slot showed another host buffer than
/// the copy the pass brought up to date for them, since the start
/// (diagnostics; for the memory line). It stays 0 while the pass and the
/// slots agree; with `VICTORY_VIEW_EXTENT=0` it counts the views that were
/// read stale.
#[cfg(feature = "diagnostics")]
pub(crate) static HEAP_VIEWS_ELSEWHERE: AtomicU64 = AtomicU64::new(0);

/// The census of the pass over buffer views picked by index (diagnostics):
/// what each slot it looks at is to `HostHeap::mirror`, and the time
/// `mirror` and `buffer_copy` took for it, by [`HeapLook`]; then passes,
/// slots, slots written since the pass before, and slots made from another
/// record that a table read once (longer ago than the tables' frames).
#[cfg(feature = "diagnostics")]
static HEAP_CENSUS: [AtomicU64; HEAP_LOOKS * 2 + 4] = [const { AtomicU64::new(0) }; HEAP_LOOKS * 2 + 4];

/// What a slot of the pass is ([`HEAP_CENSUS`]).
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
enum HeapLook {
    /// A draw's table's: left to it.
    Tabled,
    /// No view's record, nothing made: nothing to do.
    Empty,
    /// No view's record (or one gone), the slot made: made null.
    Gone,
    /// Made from this record (the quick way).
    Quick,
    /// Made from this record, found under the slot's lock.
    Same,
    /// Another record, the slot not made (written since, left for a draw).
    Fresh,
    /// Another record, the slot made from an older one.
    Other,
}

#[cfg(feature = "diagnostics")]
const HEAP_LOOKS: usize = 7;

#[cfg(feature = "diagnostics")]
const HEAP_LOOK_NAMES: [&str; HEAP_LOOKS] = ["left to tables", "empty", "made null", "quick", "same under the lock", "made (not made before)", "made again (from another record)"];

#[cfg(feature = "diagnostics")]
fn heap_look(host: &crate::descriptor::host::HostHeap, index: u32, handle: u64) -> HeapLook {
    let Some(words) = crate::descriptor::record_at(handle) else {
        return if host.shows_none(index) { HeapLook::Empty } else { HeapLook::Gone };
    };
    let key = crate::listcost::key_of(words);
    if host.quick_shows(index, key) {
        HeapLook::Quick
    } else if host.shows_record(index, key) {
        HeapLook::Same
    } else if host.shows_none(index) {
        HeapLook::Fresh
    } else {
        HeapLook::Other
    }
}

/// With the frame line: the census per frame over `frames`.
#[cfg(feature = "diagnostics")]
fn heap_census_line(frames: f64) {
    let n = HEAP_CENSUS.each_ref().map(|t| t.swap(0, Ordering::Relaxed));
    let [passes, slots, written, tabled_once] = [0, 1, 2, 3].map(|i| n[HEAP_LOOKS * 2 + i] as f64 / frames);
    if passes == 0.0 {
        return;
    }
    let parts: Vec<String> = (0..HEAP_LOOKS)
        .map(|i| format!("{} {:.0} ({:.2} ms)", HEAP_LOOK_NAMES[i], n[i] as f64 / frames, n[HEAP_LOOKS + i] as f64 / frames / 1e6))
        .collect();
    let kept = ROUND_KEPT.swap(0, Ordering::Relaxed) as f64 / frames;
    tracing::info!(
        "the heap pass's slots per frame: {passes:.1} passes, {slots:.0} slots, {written:.0} of them written since the pass before; {}; made again and once read by a table: {tabled_once:.0}; slots of the round kept as they were {kept:.0} (VICTORY_ROUND_KEEPS now {})",
        parts.join(", "),
        if round_keeps() { "on" } else { "off" },
    );
}
/// Passes over the view heap's buffer views for shaders that pick them by
/// index ([`State::heap_buffers`]), and the microseconds they took.
pub(crate) static HEAP_BUFFER_PASSES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_BUFFER_MICROS: AtomicU64 = AtomicU64::new(0);
/// Of the passes, nanoseconds since the last frame line: looking at slots,
/// the spans and refreshes of their copies, the texture side.
#[cfg(feature = "diagnostics")]
pub(crate) static HEAP_SPLIT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Passes after which every buffer slot of the heap was looked at again.
const HEAP_ROUND: u64 = 16;

/// Whether the pass keeps, for a slot of its round that nothing touched,
/// the range it found last instead of looking at the slot again
/// (`VICTORY_ROUND_KEEPS=1`; off by default; with `VICTORY_AB`).
///
/// A slot of the round, or one written since the pass before, whose record
/// is (again) the one its range was found with, whose
/// host slot is still made from that record (`HostHeap::quick_shows`: not
/// made otherwise, null or held back since), that is not left to the draws'
/// tables now, and whose record still names a view (`records_live`: a view
/// of a released resource does not, and is looked at as before, which makes
/// it null). For such a slot the look found the quick way and the same host
/// copy, since the host slot made from it shows the copy it was made with
/// (the range follows `buffer_copy`'s choice of the copy the slot shows).
/// Without it, the round's 10,000-odd unchanged slots a pass cost as much
/// as the slots it made (run `ds-ab1`, census).
pub(crate) fn round_keeps() -> bool {
    crate::opted!("VICTORY_ROUND_KEEPS")
}

/// Of `slots` (one part of the round), those for which `unchanged` finds
/// the record and range kept, not in `written` (sorted), whose record still
/// names a view (`records_live`), are taken out of `slots` and returned with
/// their range; the others stay to be looked at.
fn round_unchanged<R>(
    slots: &mut Vec<u32>,
    written: &[u32],
    mut unchanged: impl FnMut(u32) -> Option<(u64, R)>,
) -> Vec<(u32, R)> {
    let mut candidates = Vec::new();
    slots.retain(|&index| {
        if written.binary_search(&index).is_ok() {
            return true;
        }
        match unchanged(index) {
            Some((key, range)) => {
                candidates.push((index, key, range));
                false
            }
            None => true,
        }
    });
    let live = crate::descriptor::records_live(&candidates.iter().map(|c| c.1).collect::<Vec<_>>());
    let mut kept = Vec::with_capacity(candidates.len());
    for ((index, _, range), live) in candidates.into_iter().zip(live) {
        if live {
            kept.push((index, range));
        } else {
            slots.push(index);
        }
    }
    #[cfg(feature = "diagnostics")]
    ROUND_KEPT.fetch_add(kept.len() as u64, Ordering::Relaxed);
    kept
}

/// Slots of the round kept as they were since the last line ([`round_keeps`]).
#[cfg(feature = "diagnostics")]
static ROUND_KEPT: AtomicU64 = AtomicU64::new(0);

/// Whether the slots looked at again for no write are a part of them at
/// every pass, each slot at every sixteenth (`VICTORY_HEAP_SPREAD=0`: all of
/// them at every sixteenth pass, as before).
///
/// All at once was some 115 ms on a thread that records the frame, every
/// sixteenth frame (72,000 slots; run record-1: 11 ms a pass in the lines
/// without such a pass, 22 in those of ten frames with one). A slot is
/// looked at as often as before.
fn heap_spread() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_SPREAD").is_none_or(|v| v != "0"))
}

/// The host copy and range the buffer view of each of a heap's slots reads
/// ([`State::heap_buffers`]), by slot.
#[derive(Default)]
struct HeapRanges<T>(Vec<Option<(T, u64, u64)>>);

/// Whether the heap buffer pass runs once a frame for each view heap a list
/// binds, not once for all of them, and a list holds each heap's table of
/// strides by its own key (`VICTORY_SWEEP_PER_HEAP=1`, from codec-d/cool_fox
/// c64fc9b4; off by default).
fn sweep_per_heap() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SWEEP_PER_HEAP").is_some_and(|v| v == "1"))
}

/// What the heap buffer pass keeps of a view heap, on the heap
/// ([`crate::descriptor::host::HostHeap`]), so that a heap made where one was
/// let go starts afresh (codec-d/cool_fox c64fc9b4).
pub(crate) struct BufferSweep {
    passes: u64,
    ranges: HeapRanges<std::sync::Arc<crate::shadow::Shadow>>,
    /// By slot, the record its range was found with (0: none;
    /// [`round_keeps`]).
    keys: Vec<u64>,
    // Last refresh frame and covered interval for throttled, unwatched copies.
    unwatched: std::collections::HashMap<u64, (u64, u64, u64)>,
}

impl Default for BufferSweep {
    fn default() -> Self {
        Self { passes: 0, ranges: HeapRanges(Vec::new()), keys: Vec::new(), unwatched: Default::default() }
    }
}

impl<T> HeapRanges<T> {
    fn set(&mut self, slot: u32, range: Option<(T, u64, u64)>) {
        let slot = slot as usize;
        if range.is_none() && slot >= self.0.len() {
            return;
        }
        if slot >= self.0.len() {
            self.0.resize_with(slot + 1, || None);
        }
        self.0[slot] = range;
    }

    /// Forgets the slots of one of `parts` parts
    /// (`HostHeap::buffer_slots_of`).
    fn forget_part(&mut self, part: u32, parts: u32) {
        self.0.iter_mut().skip(part as usize).step_by(parts as usize).for_each(|r| *r = None);
    }

    fn ranges(&self) -> impl Iterator<Item = &(T, u64, u64)> {
        self.0.iter().flatten()
    }
}

#[cfg(test)]
mod oracle_word_tests {
    use super::{own_word, told_at};
    use victory_shader::emit::{USER_MEMORY_BASE, USER_ROOT_ADDRESS, USER_SAMPLER, USER_VIEW_ADDRESS, USER_VIEW_BIAS};

    /// Only the slots of the list's own views of title memory are names; title
    /// addresses (of root views and buffer views), a view's bias and sampler
    /// slots are values, so that a title view that differs between the host
    /// form's call and the stream's run is a difference.
    #[test]
    fn only_the_lists_own_words_are_names() {
        assert!(own_word(USER_MEMORY_BASE).is_some());
        for kind in [USER_ROOT_ADDRESS, USER_ROOT_ADDRESS + 1, USER_VIEW_ADDRESS, USER_VIEW_ADDRESS + 1, USER_VIEW_BIAS, USER_SAMPLER] {
            assert_eq!(own_word(kind), None, "kind {kind}");
        }
    }

    /// A fixed layout's filter sends a span: a word before it or past it is
    /// not in the call, one in it is at 3 plus its place in the span.
    #[test]
    fn a_word_is_told_where_the_call_carries_it() {
        assert_eq!(told_at(0, 0, 1), Some(3));
        assert_eq!(told_at(5, 2, 4), Some(6));
        assert_eq!(told_at(1, 2, 4), None, "before the span");
        assert_eq!(told_at(6, 2, 4), None, "past the span");
    }
}

#[cfg(test)]
mod heap_range_tests {
    use super::{HEAP_ROUND, HeapRanges, round_unchanged};

    /// A slot of the round is kept only if it was not written, its record
    /// and range were kept, and its record still names a view.
    #[test]
    fn the_round_keeps_only_what_nothing_touched() {
        // A constant buffer's record names its view whole (always there); a
        // table entry far past any made does not.
        let constant = |i: u64| (1u64 << 30 | 1) << 32 | i;
        let gone = 0x7fff_fff0u64 | 1 << 32;
        let mut slots = vec![1, 2, 3, 4, 5];
        let written = [2];
        let kept = round_unchanged(&mut slots, &written, |index| match index {
            1 | 2 => Some((constant(u64::from(index)), index * 10)),
            3 => None,
            4 => Some((gone, 40)),
            _ => Some((constant(5), 50)),
        });
        assert_eq!(kept, vec![(1, 10), (5, 50)]);
        slots.sort_unstable();
        // Written (2), nothing kept (3), the view gone (4): looked at.
        assert_eq!(slots, vec![2, 3, 4]);
    }

    /// Round by round every slot is looked at again once, whatever was
    /// written between, and what a slot holds is what was found last.
    #[test]
    fn every_slot_is_looked_at_again_in_a_round() {
        const SLOTS: u32 = 1000;
        let mut ranges = HeapRanges(Vec::new());
        ranges.set(7, None);
        assert_eq!(ranges.ranges().count(), 0);
        for slot in (0..SLOTS).step_by(3) {
            ranges.set(slot, Some(((), 0, 1)));
        }
        let parts = HEAP_ROUND as u32;
        for pass in 1..=HEAP_ROUND {
            let part = (pass % HEAP_ROUND) as u32;
            ranges.forget_part(part, parts);
            for slot in (0..SLOTS).step_by(3).filter(|slot| slot % parts == part) {
                assert!(ranges.0[slot as usize].is_none(), "slot {slot} not forgotten");
                ranges.set(slot, Some(((), pass, pass)));
            }
            assert_eq!(ranges.ranges().count(), SLOTS.div_ceil(3) as usize);
        }
        assert!(ranges.ranges().all(|r| r.1 != 0), "a slot not looked at in a round");
        ranges.set(3, None);
        assert_eq!(ranges.ranges().count(), SLOTS.div_ceil(3) as usize - 1);
    }

    /// The spans of 4,400 copies from the ranges of 72,000 slots, as a pass
    /// makes them, by slot and from the table they were in. Run with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn spans_of_a_pass() {
        use std::collections::HashMap;
        use std::sync::Arc;
        let copies: Vec<Arc<u64>> = (0..4400).map(Arc::new).collect();
        let (mut table, mut slots) = (HashMap::new(), HeapRanges(Vec::new()));
        for slot in 0..72_000u32 {
            let copy = &copies[slot as usize * 7919 % 4400];
            table.insert(slot, (copy.clone(), u64::from(slot), u64::from(slot) + 64));
            slots.set(slot, Some((copy.clone(), u64::from(slot), u64::from(slot) + 64)));
        }
        fn join<S: std::hash::BuildHasher + Default>(ranges: &mut dyn Iterator<Item = &(Arc<u64>, u64, u64)>) -> usize {
            let mut spans: HashMap<usize, (Arc<u64>, u64, u64), S> = HashMap::default();
            for (copy, from, to) in ranges {
                let span = spans.entry(Arc::as_ptr(copy) as usize).or_insert_with(|| (copy.clone(), *from, *to));
                span.1 = span.1.min(*from);
                span.2 = span.2.max(*to);
            }
            spans.len()
        }
        let best = |f: &mut dyn FnMut() -> usize| {
            (0..30)
                .map(|_| {
                    let t = std::time::Instant::now();
                    assert_eq!(f(), 4400);
                    t.elapsed().as_secs_f64() * 1e3
                })
                .fold(f64::MAX, f64::min)
        };
        println!(
            "{:.2} ms from the table, {:.2} ms by slot",
            best(&mut || join::<std::hash::RandomState>(&mut table.values())),
            best(&mut || join::<std::hash::BuildHasherDefault<crate::host::AddressHash>>(&mut slots.ranges())),
        );
    }
}

/// Textures brought up to date for shaders that pick them by index
/// ([`State::heap_textures`]), the bytes of their memory, and the slots
/// still waiting.
pub(crate) static HEAP_TEXTURES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURE_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURES_WAITING: AtomicU64 = AtomicU64::new(0);
/// Passes that made no texture because the card had no room
/// (`crate::resource::room`), for the memory line.
pub(crate) static HEAP_TEXTURES_FULL: AtomicU64 = AtomicU64::new(0);

/// Frames after a whole upload of a texture picked by index at which its
/// memory is looked at again, each counted from the look before.
const RECHECK_FRAMES: [u64; 5] = [4, 12, 40, 120, 400];

/// Looks at uploaded textures picked by index that found the memory as it
/// was, and that found it changed (uploaded again), since the start.
pub(crate) static HEAP_TEXTURES_RECHECKED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The census of `State::heap_textures` (diagnostics), since the last line:
/// passes, slots taken from the queue; looks of uploaded textures that found
/// them as they were, changed, and their nanoseconds; `texture::unchanged`
/// that found the host copy holds the bytes, that did not, and their
/// nanoseconds; fingerprints taken after that, nanoseconds; uploads
/// recorded (`readable`), nanoseconds.
#[cfg(feature = "diagnostics")]
static TEX_CENSUS: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];

#[cfg(feature = "diagnostics")]
fn tex_census(at: usize, n: u64) {
    TEX_CENSUS[at].fetch_add(n, Ordering::Relaxed);
}

#[cfg(feature = "diagnostics")]
fn tex_census_line(frames: f64) {
    let n = TEX_CENSUS.each_ref().map(|t| t.swap(0, Ordering::Relaxed) as f64 / frames);
    if n[0] == 0.0 {
        return;
    }
    tracing::info!(
        "textures picked by index, the pass per frame: {:.1} passes, {:.0} slots taken; looks after upload {:.0} as they were, {:.0} changed, {:.2} ms; host copy checked {:.0} the same, {:.0} not, {:.2} ms; fingerprints after it {:.0}, {:.2} ms; uploads recorded {:.0}, {:.2} ms",
        n[0], n[1], n[2], n[3], n[4] / 1e6, n[5], n[6], n[7] / 1e6, n[8], n[9] / 1e6, n[10], n[11] / 1e6
    );
}

/// Uploads of textures already on the card made while it had no room for
/// new ones, since the start.
pub(crate) static HEAP_TEXTURES_REUPLOADED_FULL: AtomicU64 = AtomicU64::new(0);

/// Whether a pass over the textures picked by index on a full card holds
/// back the slots that need a new host copy (`VICTORY_FULL_CARD_PASS=0`:
/// no, as before: they stay due, each pass looks at the same ones again
/// and stops at the 257th). Held back, such a slot is looked at again
/// after about four seconds or as soon as the card has room, and the pass
/// goes on to the slots behind it: the ones whose host copy exists and
/// only wants bringing up to date, and the ones whose memory went (letting
/// their host copies go is what makes room). What is uploaded while the
/// card has room is the same either way.
fn full_card_pass() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FULL_CARD_PASS").is_none_or(|v| v != "0"))
}

/// Whether a texture that has its host copy is still brought up to date
/// while the card has no room for new ones (`VICTORY_REUPLOAD_WHEN_FULL=0`:
/// no).
fn reupload_when_full() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_REUPLOAD_WHEN_FULL").is_none_or(|v| v != "0"))
}

/// Whether textures picked by index are looked at again after their upload
/// (`VICTORY_HEAP_RECHECK=0`: no).
fn heap_recheck() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_RECHECK").is_none_or(|v| v != "0"))
}
/// Times a placed texture's slot was passed over because its memory is not
/// mapped.
pub(crate) static HEAP_TEXTURES_SAME: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURES_AWAY: AtomicU64 = AtomicU64::new(0);
/// Slots the pass found up to date already: their texture is uploaded by
/// the draws that read it through a table (it has a staging buffer).
pub(crate) static HEAP_TEXTURES_TABLED: AtomicU64 = AtomicU64::new(0);
/// The queue of textures picked by index at the last pass
/// (`TextureQueue::census`): slots in it, due, waiting for their memory,
/// uploaded in part, the frames the oldest due one has waited, and uploaded
/// whole waiting only for a look again.
pub(crate) static HEAP_TEXTURES_QUEUE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Since the start: looks at a slot uploaded in part that found no more of
/// its memory mapped; uploads of textures not all mapped; and of those,
/// the ones whose first page was not there (asked by the first page alone,
/// as before, they counted as not there at all).
pub(crate) static HEAP_TEXTURES_PARTLY: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Marks the last traced draw as not run on the host.
#[cfg(feature = "diagnostics")]
fn dropped(pipeline: usize) {
    crate::pipeline::note_drop(pipeline as This);
    if let Some(last) = FRAME.lock().unwrap_or_else(|e| e.into_inner()).last_mut() {
        last.push_str(" DROPPED");
    }
}

/// Dispatches run on the host so far.
static DISPATCHED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn dispatched() -> u64 {
    DISPATCHED.load(Ordering::Relaxed)
}

/// What a render target or depth view of the host is made from: the host
/// texture, and [`crate::descriptor::RtvRecord::key`].
type TargetKey = (usize, (usize, [u32; 7]));

/// The host address of a root view: its buffer's host copy, or for a
/// constant buffer not 256-byte aligned there (the console needs 16) a
/// copy in upload memory.
/// shortcut: a root view has no size; constant buffers are taken as 64 KiB
/// (cut at their buffer's end), other views as all that is left of their
/// buffer. (They were taken as 1 MiB: 1,452 of the 2,021 mesh vertex
/// streams of a cutscene frame reach further, and what lay past the first
/// megabyte was never brought up to date - meshes without bodies, exploded
/// triangles. `VICTORY_ROOT_VIEW_MB` sets a limit again.)
/// Also whether the address lasts for later draws of the list (false: a copy
/// in upload memory made now).
thread_local! {
    /// The title address of the constant buffer `State::table_constant` bound
    /// last (for the oracle's meaning of the host address it bound).
    static TABLE_CONSTANT_AT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn root_view_at(list: &HostList, address: u64, srv: bool) -> Option<(u64, bool)> {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let limit = *LIMIT.get_or_init(|| {
        std::env::var("VICTORY_ROOT_VIEW_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(u64::MAX, |mb| mb << 20)
    });
    let shadow = crate::shadow::find(address, 1)?;
    let len = shadow
        .left(address)
        .min(if srv { limit } else { 1 << 16 });
    let gpu = shadow.gpu(address);
    if srv || gpu % 256 == 0 {
        #[cfg(feature = "diagnostics")]
        crate::bufmap::reading(crate::bufmap::Read::Root);
        shadow.refresh(list, address, len);
        #[cfg(feature = "diagnostics")]
        crate::book::root(gpu, len);
        return Some((gpu, true));
    }
    list.fill_scratch(address as *const u8, len).map(|gpu| (gpu, false))
}

thread_local! {
    /// Whether the last [`State::table_constant`] of this thread gave the title's bytes in
    /// place (`crate::rootlayout::table_views_in_place`), for the count of such binds.
    static PLACED_VIEW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The title memory (address, bytes) the last [`State::table_constant`] of this thread
    /// bound in the owned buffer itself (`crate::rootlayout::table_views_owned`); no bytes: it
    /// did not. The caller tells the owned buffer of the read if it sends the view.
    static OWNED_READ: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

fn set(roots: &mut Vec<Root>, slot: u32, root: Root) {
    let slot = slot as usize;
    if roots.len() <= slot {
        roots.resize(slot + 1, Root::None);
    }
    roots[slot] = root;
}

/// Counts a slot of the heap pass when the look at it ends ([`HEAP_CENSUS`]):
/// its class, when the look began, whether a table read it once.
#[cfg(feature = "diagnostics")]
struct Census(Option<HeapLook>, std::time::Instant, bool);

#[cfg(feature = "diagnostics")]
impl Drop for Census {
    fn drop(&mut self) {
        let Some(class) = self.0 else { return };
        HEAP_CENSUS[class as usize].fetch_add(1, Ordering::Relaxed);
        HEAP_CENSUS[HEAP_LOOKS + class as usize].fetch_add(self.1.elapsed().as_nanos() as u64, Ordering::Relaxed);
        if matches!(class, HeapLook::Other | HeapLook::Fresh) && self.2 {
            HEAP_CENSUS[HEAP_LOOKS * 2 + 3].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The pass over the buffer views of `heap` that shaders pick by index
/// ([`State::heap_buffers`]): their host slots are made, and the host copies
/// they show are to be refreshed.
fn heap_buffer_pass(heap: &crate::descriptor::Heap, host: &crate::descriptor::host::HostHeap, frame: u64) -> Vec<crate::host::aside::Refresh> {
    let started = std::time::Instant::now();
    // Per host heap: the host copy and range each slot's buffer view
    // reads, kept from pass to pass. Only the slots written since the
    // last pass are looked at again (83,000 slots a pass otherwise, 0.1 s
    // at best); all of them every 16 passes, because a view of a
    // released resource goes stale without a write, and a slot written
    // before its memory had a host copy is only made then.
    let mut kept = host.buffer_sweep.lock().unwrap_or_else(|e| e.into_inner());
    let BufferSweep { passes, ranges, keys, unwatched } = &mut *kept;
    // (Ranges kept for slots of the round nothing touched: `round_keeps`.)
    let keeps = round_keeps() && heap_spread() && !crate::picked::on();
    let changed = host.buffer_changes();
    #[cfg(feature = "diagnostics")]
    let changed_count = changed.len();
    let all = *passes == 0 || (*passes % HEAP_ROUND == 0 && !heap_spread());
    let slots = if all {
        ranges.0.clear();
        host.buffer_slots()
    } else if heap_spread() {
        // The written ones, and this pass's part of the others.
        let (part, parts) = ((*passes % HEAP_ROUND) as u32, HEAP_ROUND as u32);
        let mut slots = host.buffer_slots_of::<{ HEAP_ROUND as u32 }>(part);
        let unchanged = if keeps {
            // The written ones too: one written with the record it had (the
            // pass's own making of a slot counts as a write, and so does a
            // record copied over itself) is found as it was. Each slot once.
            slots.extend(changed.iter().copied());
            slots.sort_unstable();
            slots.dedup();
            round_unchanged(&mut slots, &[], |index| {
                let key = heap.handle(index).and_then(crate::descriptor::record_at).map_or(0, crate::listcost::key_of);
                let range = ranges.0.get(index as usize).and_then(Option::as_ref)?;
                (key != 0
                    && keys.get(index as usize) == Some(&key)
                    && host.quick_shows(index, key)
                    && !host.copied_tabled(index, frame))
                .then(|| (key, range.clone()))
            })
        } else {
            Vec::new()
        };
        ranges.forget_part(part, parts);
        for (index, range) in unchanged {
            ranges.set(index, Some(range));
        }
        if !keeps {
            slots.extend(changed);
        }
        slots
    } else {
        changed
    };
    *passes += 1;
    // Whether the device was there before the pass: a view that removes
    // it is named below.
    static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let alive = !GONE.load(Ordering::Relaxed) && crate::descriptor::host::device_removed().is_none();
    let mut unordered = Vec::new();
    /// The title's heap, for the threads that look.
    struct Shared<'a>(&'a crate::descriptor::Heap);
    // SAFETY: a heap is free-threaded (its methods are called by any thread of
    // the title's), and it lives until all of them have looked.
    unsafe impl Sync for Shared<'_> {}
    impl Shared<'_> {
        fn handle(&self, index: u32) -> Option<u64> {
            self.0.handle(index)
        }
    }
    let heap = Shared(heap);
    // What a slot of the title's shows: its copy and range, and whether it is
    // an unordered view.
    #[cfg(feature = "diagnostics")]
    {
        HEAP_CENSUS[HEAP_LOOKS * 2].fetch_add(1, Ordering::Relaxed);
        HEAP_CENSUS[HEAP_LOOKS * 2 + 1].fetch_add(slots.len() as u64, Ordering::Relaxed);
        HEAP_CENSUS[HEAP_LOOKS * 2 + 2].fetch_add(changed_count as u64, Ordering::Relaxed);
    }
    let look = |index: u32| {
        // A draw's table's: the draw brings what it reads up to date.
        if host.copied_tabled(index, frame) {
            #[cfg(feature = "diagnostics")]
            HEAP_CENSUS[HeapLook::Tabled as usize].fetch_add(1, Ordering::Relaxed);
            return None;
        }
        // (The record the range is found with, for `round_keeps`.)
        let key = if keeps {
            heap.handle(index).and_then(crate::descriptor::record_at).map_or(0, crate::listcost::key_of)
        } else {
            0
        };
        #[cfg(feature = "diagnostics")]
        let (class, began) = (heap.handle(index).map(|h| heap_look(host, index, h)), std::time::Instant::now());
        #[cfg(feature = "diagnostics")]
        let _census = Census(class, began, host.tabled_ever(index));
        let view = host.mirror(index, heap.handle(index)?, true)?;
        // The copy the slot shows (`buffer_copy`), not the one the
        // view's range alone would find.
        let (shadow, address, len) = crate::descriptor::host::buffer_copy(&view)?;
        #[cfg(feature = "diagnostics")]
        if host.shows(index, &shadow.buffer) == Some(false) {
            HEAP_VIEWS_ELSEWHERE.fetch_add(1, Ordering::Relaxed);
        }
        let written = crate::picked::on() && view_kind(&view) == Some(ResourceType::Uav);
        Some(((shadow, address, address + len), written, key))
    };
    // Some slots at a time, on several threads.
    const AT_A_TIME: usize = 256;
    let parts: Vec<&[u32]> = slots.chunks(AT_A_TIME).collect();
    let found: Vec<std::sync::OnceLock<Vec<_>>> = parts.iter().map(|_| Default::default()).collect();
    crate::land::each_view(false, parts.len(), &|n| {
        let looked: Vec<_> = parts[n].iter().map(|&index| (index, look(index))).collect();
        // (After each piece while the device lives: a cheap query.)
        if alive
            && let Some(why) = crate::descriptor::host::device_removed()
            && !GONE.swap(true, Ordering::Relaxed)
        {
            let last: Vec<String> = parts[n]
                .iter()
                .filter_map(|&i| crate::descriptor::view(heap.handle(i)?).map(|v| format!("{i}: {v:?}")))
                .map(|s| s.chars().take(200).collect())
                .collect();
            tracing::error!(why, "the host device went while buffer views of the heap were made; perhaps one of: {last:#?}");
            crate::host::log_removal_context();
        }
        let _ = found[n].set(looked);
    });
    for (index, shows) in found.into_iter().filter_map(std::sync::OnceLock::into_inner).flatten() {
        let range = shows.map(|(range, written, key)| {
            if written {
                unordered.push(range.clone());
            }
            if keeps {
                if keys.len() <= index as usize {
                    keys.resize(index as usize + 1, 0);
                }
                keys[index as usize] = key;
            }
            range
        });
        if range.is_none()
            && let Some(key) = keys.get_mut(index as usize)
        {
            *key = 0;
        }
        ranges.set(index, range);
    }
    if crate::picked::on() {
        crate::picked::shown(unordered, all);
    }
    #[cfg(feature = "diagnostics")]
    let looked = std::time::Instant::now();
    // Per host copy, the span its picked views cover.
    let mut spans: crate::host::ByCopy<(std::sync::Arc<crate::shadow::Shadow>, u64, u64)> = Default::default();
    let mut views = 0u32;
    for (shadow, from, to) in ranges.ranges() {
        views += 1;
        let key = std::sync::Arc::as_ptr(shadow) as usize;
        let span = spans.entry(key).or_insert_with(|| (shadow.clone(), *from, *to));
        span.1 = span.1.min(*from);
        span.2 = span.2.max(*to);
    }
    let bytes: u64 = spans.values().map(|s| s.2 - s.1).sum();
    // Memory that is not write-watched is copied whole by every refresh.
    // It was once refreshed only every 120 frames (unmapped pages read
    // one by one cost 14 GB a frame in run 11, before they were
    // remembered): streamed geometry then drew from stale buffers, and
    // the garbage ended runs (the card stopped answering 14-90 frames
    // into the opening cutscene; with every frame it ran on). The pass
    // costs some 30 ms a frame this way.
    static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let every = *EVERY.get_or_init(|| {
        std::env::var("VICTORY_UNWATCHED_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(1)
    });
    let mut found = Vec::with_capacity(spans.len());
    let mut next_unwatched = std::collections::HashMap::new();
    for (shadow, from, to) in spans.values() {
        if every > 1 && shadow.unwatched() {
            let id = shadow.id();
            if let Some(&(last, low, high)) = unwatched.get(&id)
                && frame >= last && frame - last < every && low <= *from && *to <= high
            {
                next_unwatched.insert(id, (last, low, high));
                continue;
            }
            next_unwatched.insert(id, (frame, *from, *to));
        }
        found.push((shadow.clone(), *from, (*to).min(*from + shadow.left(*from))));
    }
    *unwatched = next_unwatched;
    drop(kept);
    #[cfg(feature = "diagnostics")]
    let refreshed = std::time::Instant::now();
    crate::watch::look_at_holes();
    crate::seal::frame();
    #[cfg(feature = "diagnostics")]
    for (sum, time) in HEAP_SPLIT.iter().zip([looked - started, refreshed - looked]) {
        sum.fetch_add(time.as_nanos() as u64, Ordering::Relaxed);
    }
    static LOGGED: AtomicU64 = AtomicU64::new(0);
    // The first pass and every growth of the set by half.
    let seen = LOGGED.load(Ordering::Relaxed);
    if u64::from(views) > seen + seen / 2 {
        LOGGED.store(u64::from(views), Ordering::Relaxed);
        tracing::info!(
            slots = slots.len(),
            views,
            copies = spans.len(),
            mb = bytes >> 20,
            ms = started.elapsed().as_millis(),
            "buffer views of the heap made ready for shaders that pick them by index"
        );
    }
    found
}

/// Binding by a fixed root layout (`crate::rootlayout`, `VICTORY_TITLE_ROOTS=1`).
impl State {
    /// Whether the host list has a fixed root signature's parameters as `self.sent` says: its
    /// root signature is the one they were sent under.
    fn sent_holds(&self, compute: bool) -> bool {
        let c = usize::from(compute);
        !crate::rootlayout::resend() && self.sent[c].root != 0 && self.sent[c].root == self.host_roots[c]
    }

    /// Whether a view or table `value` must go to host parameter `param`: always, except under
    /// a fixed root signature whose host list has it already. Counted.
    fn send_view(&mut self, compute: bool, param: u32, value: u64) -> bool {
        use crate::rootlayout::{Count, count};
        let send = !self.sent_holds(compute) || self.sent[usize::from(compute)].view(param, value);
        count(if send { Count::HostViews } else { Count::Unchanged }, 1);
        if send {
            self.seen_view(compute, param, value);
        }
        send
    }

    /// A root view or table `value` given at `param`: counted for the split,
    /// with whether the host list had it (`crate::bindsplit`).
    #[inline]
    fn seen_view(&mut self, compute: bool, param: u32, value: u64) {
        use crate::bindsplit::{Count, count, on};
        if !on() {
            return;
        }
        if compute {
            count(Count::ComputeSets, 1);
            return;
        }
        count(Count::Views, 1);
        if self.seen.view(param, value) {
            count(Count::ViewsSame, 1);
        }
    }

    /// Root constants `values` given at `param`, likewise.
    #[inline]
    fn seen_words(&mut self, compute: bool, param: u32, values: &[u32]) {
        use crate::bindsplit::{Count, count, hash_words, on};
        if !on() {
            return;
        }
        if compute {
            count(Count::ComputeSets, 1);
            return;
        }
        count(Count::Words, 1);
        if self.seen.words(param, hash_words(values)) {
            count(Count::WordsSame, 1);
        }
    }

    /// Root constants `values` for host parameter `param`: those the host list lacks.
    /// `own`: the indexes into `values` of words that are the list's own, for the oracle
    /// (`own_word`); the others are compared as values.
    /// `told`: words that stand for a meaning (a table made for the draw, by the title records
    /// it was made from).
    #[allow(clippy::too_many_arguments)]
    fn send_constants(
        &mut self,
        list: &HostList,
        compute: bool,
        param: u32,
        values: &[u32],
        words: bool,
        own: &[(usize, &'static str)],
        told: &[(usize, u64)],
    ) {
        use crate::rootlayout::{Count, count};
        let span = if self.sent_holds(compute) {
            self.sent[usize::from(compute)].constants(param, values)
        } else {
            Some((0, values.len() as u32))
        };
        let Some((first, n)) = span else {
            count(Count::Unchanged, 1);
            return;
        };
        count(if words { Count::HostWords } else { Count::HostConstants }, 1);
        // (Counted by what was sent: `first` is 0 unless a fixed layout's filter cut it.)
        if first == 0 {
            self.seen_words(compute, param, &values[..n as usize]);
        }
        let from = values[first as usize..].as_ptr().cast();
        // (The tap writes the call down as parameter, count, offset, values.)
        for &(index, kind) in own {
            if let Some(at) = told_at(index, first, n) {
                crate::list::oracle::name_word(list, at, kind);
            }
        }
        for &(index, meaning) in told {
            if let Some(at) = told_at(index, first, n) {
                crate::list::oracle::name_word_as(list, at, meaning, "a table made for the draw, by its title records");
            }
        }
        // SAFETY: an open list; the parameter holds `first + n` constants.
        unsafe {
            if compute {
                list.list.SetComputeRoot32BitConstants(param, n, from, first);
            } else {
                list.list.SetGraphicsRoot32BitConstants(param, n, from, first);
            }
        }
    }

    /// The title's parameters a stage reads, and its host words, under a fixed layout: the
    /// title's values as it set them (a table's offset, or that of the copy `tables` made: `made`)
    /// into the host parameter of the same index, our words into their block.
    fn fixed_words(
        &mut self,
        list: &HostList,
        compute: bool,
        stage: &crate::pipeline::host::Stage,
        layout: &crate::rootlayout::Layout,
        made: &[(u8, u32)],
        made_meanings: &[(u8, u64)],
        memory: Option<&crate::memory::Ready>,
    ) {
        use crate::rootlayout::TitleParam;
        let t = stage.translated();
        // The slots it reads, each once.
        let mut read = [0u64; 4];
        for u in &t.host.user_data {
            if matches!(u.root, RootType::Constants | RootType::Table) {
                read[usize::from(u.slot) / 64] |= 1 << (u.slot % 64);
            }
        }
        let pixel = stage.shader.stage == "pixel";
        for slot in (0..=255u8).filter(|&s| read[usize::from(s) / 64] >> (s % 64) & 1 != 0) {
            let mut room = [0u32; crate::rootlayout::ROOT_DWORDS as usize];
            let mut own: &[(usize, &'static str)] = &[];
            let mut told = [(0usize, 0u64); 1];
            let mut told_n = 0;
            let values: &[u32] = match layout.title.get(usize::from(slot)) {
                Some(TitleParam::Table) => {
                    room[0] = match made.iter().find(|m| m.0 == slot) {
                        Some(&(_, offset)) => {
                            match made_meanings.iter().find(|m| m.0 == slot) {
                                Some(&(_, meaning)) => {
                                    told[0] = (0, meaning);
                                    told_n = 1;
                                }
                                None => own = &[(0, "a table's place made for the draw")],
                            }
                            offset
                        }
                        None => self.user_value(compute, slot, RootType::Table, 0),
                    };
                    &room[..1]
                }
                Some(&TitleParam::Constants(n)) => {
                    let n = (n as usize).min(room.len());
                    match self.roots_ref(compute).get(usize::from(slot)) {
                        Some(Root::Constants(c)) => {
                            for (to, from) in room[..n].iter_mut().zip(c) {
                                *to = *from;
                            }
                        }
                        _ => once!(slot, "a shader reads root constants the title did not set"),
                    }
                    &room[..n]
                }
                // (`Layout::fits` let no other through.)
                _ => continue,
            };
            self.send_constants(list, compute, layout.title_param(slot, pixel), values, false, own, &told[..told_n]);
        }
        if let Some((param, words)) = stage.user_data {
            let mut room = [0u32; crate::rootlayout::HOST_WORDS_MOST as usize];
            let mut own = Vec::new();
            for u in &t.host.user_data {
                let RootType::Other(kind) = u.root else { continue };
                if crate::list::oracle::naming()
                    && let Some(what) = own_word(kind)
                {
                    own.push((u.index as usize, what));
                }
                let value = if kind == victory_shader::emit::USER_SAMPLER {
                    stage.sampler_slots.get(u.dword as usize).copied().unwrap_or(0)
                } else {
                    self.host_word(compute, kind, u.slot, u.dword, memory)
                };
                if let Some(at) = room.get_mut(u.index as usize) {
                    *at = value;
                }
            }
            #[cfg(feature = "diagnostics")]
            {
                self.user.clear();
                self.user.extend_from_slice(&room[..words as usize]);
            }
            self.send_constants(list, compute, param, &room[..(words as usize).min(room.len())], true, &own, &[]);
        }
    }
}

/// Which of our words among root constants (by its kind,
/// `victory_shader::emit::USER_*`) are a thing of the list's own for the oracle
/// (`crate::list::oracle`: compared by the one-to-one matching of names), and
/// what: the slots of the list's own views of title memory. The others are
/// values the title's state gives, compared as they are: the title addresses
/// of root views and of buffer views (`host_word`: `descriptor::host::view_address`
/// is the view's title address), a view's start within its 16 bytes, sampler
/// slots, and the zeros of dispatch words.
impl State {
    /// What a table made for a draw from title table `slot` stands for, for the oracle: the
    /// title's table and the records the shader reads of it as they are now (`plan`: up to the
    /// group's last descriptor, at most 1,024). The host form makes the table at the title's
    /// call, the stream at its run; a title write of those records between the two is then a
    /// difference, which the one-to-one matching of the table's own place could not show.
    fn table_meaning(&self, compute: bool, slot: u8, plan: &TablePlan) -> u64 {
        let handle = match self.roots_ref(compute).get(usize::from(slot)) {
            Some(&Root::Table(handle)) => handle,
            _ => 0,
        };
        let n = plan.groups.iter().find(|g| g.slot == slot).map_or(0, |g| u64::from(g.max_dword) + 1).min(1024);
        let views: Vec<Option<crate::descriptor::View>> =
            (0..n).map(|d| if handle == 0 { None } else { crate::descriptor::view(handle + d * 4) }).collect();
        crate::list::oracle::meaning_of(&(handle, views))
    }
}

/// Where word `index` of a root constants' call that sends `n` of them from
/// `first` on is in the tap's account of it (parameter, count, offset, values),
/// if it is sent.
fn told_at(index: usize, first: u32, n: u32) -> Option<usize> {
    index.checked_sub(first as usize).filter(|&at| at < n as usize).map(|at| 3 + at)
}

pub(crate) fn own_word(kind: u32) -> Option<&'static str> {
    (kind == victory_shader::emit::USER_MEMORY_BASE).then_some("the list's views of title memory")
}

impl State {
    pub(crate) fn reset(&mut self, pipeline: This) {
        *self = State::default();
        self.pipeline = pipeline as usize;
    }

    /// The host pipeline of the title pipeline bound, in the root layout this list goes by.
    /// The layout is the switch's (`crate::rootlayout::active`) at the list's first look-up and
    /// stays until the title resets the list (`crate::rootlayout::latched`): under `VICTORY_AB`
    /// the switch changes at a present, in the middle of lists being translated.
    fn host<'a>(&self) -> Option<&'a HostPipeline> {
        if !crate::rootlayout::latched() {
            return crate::pipeline::host_pipeline(self.pipeline as This);
        }
        let fixed = match self.form.load(Ordering::Relaxed) {
            0 => {
                let fixed = crate::rootlayout::active();
                self.form.store(1 + u8::from(fixed), Ordering::Relaxed);
                fixed
            }
            form => form == 2,
        };
        crate::pipeline::host_pipeline_in(self.pipeline as This, fixed)
    }

    /// The title's topology; console-only ones become host lists (see
    /// [`crate::primitive`]).
    pub(crate) fn set_topology(&mut self, list: &HostList, topology: u32) {
        self.topology = topology;
        self.topology_set = true;
        let host = match topology {
            RECTANGLES => 4,
            TRIANGLE_FAN | LINE_LOOP | QUADS | QUAD_STRIP => {
                once!(topology, "console topology drawn as a triangle list");
                4
            }
            t => t,
        };
        if self.given.active(std::ptr::from_ref(list) as usize) {
            let skip = self.given.same_topology(host as i32);
            crate::samestate::count(crate::samestate::What::Topology, skip);
            if skip {
                return;
            }
        }
        // SAFETY: an open list.
        unsafe {
            list.list
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(host as i32))
        };
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: This) {
        self.pipeline = pipeline as usize;
    }

    pub(crate) fn set_heaps(&mut self, heaps: &[This]) {
        self.heaps = [0; 2];
        for &h in heaps {
            if !h.is_null() {
                let samplers = crate::descriptor::heap(h).samplers();
                self.heaps[usize::from(samplers)] = h as usize;
            }
        }
    }

    fn roots(&mut self, compute: bool) -> &mut Vec<Root> {
        if compute {
            &mut self.compute
        } else {
            &mut self.graphics
        }
    }

    pub(crate) fn set_table(&mut self, compute: bool, slot: u32, handle: u64) {
        crate::rootlayout::count(crate::rootlayout::Count::TitleSets, 1);
        set(self.roots(compute), slot, Root::Table(handle));
    }

    pub(crate) fn set_view(&mut self, compute: bool, slot: u32, address: u64) {
        crate::rootlayout::count(crate::rootlayout::Count::TitleSets, 1);
        set(self.roots(compute), slot, Root::View(address));
    }

    pub(crate) fn set_constants(&mut self, compute: bool, slot: u32, values: &[u32], offset: u32) {
        crate::rootlayout::count(crate::rootlayout::Count::TitleSets, 1);
        let roots = self.roots(compute);
        let s = slot as usize;
        if !matches!(roots.get(s), Some(Root::Constants(_))) {
            set(roots, slot, Root::Constants(Vec::new()));
        }
        if let Root::Constants(c) = &mut roots[s] {
            let end = offset as usize + values.len();
            if c.len() < end {
                c.resize(end, 0);
            }
            c[offset as usize..end].copy_from_slice(values);
        }
    }

    pub(crate) fn set_vertex_buffers(&mut self, start: u32, views: &[VertexView]) {
        for (i, v) in views.iter().enumerate() {
            if let Some(slot) = self.vertex.get_mut(start as usize + i) {
                *slot = *v;
            }
        }
    }

    pub(crate) fn clear_vertex_buffers(&mut self, start: u32, count: u32) {
        for slot in self.vertex.iter_mut().skip(start as usize).take(count as usize) {
            *slot = VertexView::default();
        }
    }

    pub(crate) fn set_index_buffer(&mut self, view: Option<&IndexView>) {
        self.index = view.copied().unwrap_or_default();
    }

    /// Render targets and depth, set on the host list at once, unless it has
    /// the same ones already: the title sets the same targets again and
    /// again, each time a host view per target and a call of the driver
    /// (25,662 times in a frame of another fork). `VICTORY_BIND_CACHE=0`
    /// sets them every time.
    pub(crate) fn set_targets(&mut self, list: &HostList, handles: &[u64], depth: u64) {
        let Some(host) = crate::host::host() else {
            return;
        };
        self.target_handles.clear();
        self.target_handles.extend_from_slice(handles);
        self.depth_handle = depth;
        self.targets_set = true;
        self.targets.clear();
        let mut views = Vec::with_capacity(handles.len());
        let mut keys = Vec::with_capacity(handles.len());
        for &h in handles.iter().take(D3D12_SIMULTANEOUS_RENDER_TARGET_COUNT as usize) {
            let Some(record) = crate::descriptor::rtv_record(h) else {
                once!(
                    handle = format_args!("{h:#x}"),
                    "render target without a recorded view"
                );
                continue;
            };
            let Some(texture) = crate::resource::host_resource(record.resource) else {
                // A typed null view (or a target without a host copy) still
                // takes its slot: left out, the next live target would move
                // into it and the pixel shader's outputs reach the wrong
                // targets.
                // shortcut: a view without a description or a format has no
                // null view to stand for it and is left out, as before.
                let null = record
                    .desc()
                    .filter(|d| d.Format.0 != 0 && d.ViewDimension.0 != 0);
                if let Some(desc) = null {
                    views.push((None, Some(desc)));
                    keys.push((0, record.key()));
                }
                continue;
            };
            self.targets.push(record.resource as usize);
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(record.resource);
            views.push((Some(texture), record.desc()));
            keys.push((texture.as_raw() as usize, record.key()));
        }
        self.depth = 0;
        self.depth_state = DEPTH_WRITE;
        let dsv = crate::descriptor::dsv_record(depth).and_then(|record| {
            let texture = crate::resource::host_resource(record.resource)?;
            self.depth = record.resource as usize;
            self.depth_state = depth_state(texture, record.depth_desc().as_ref());
            if crate::resource::depth_and_unordered(record.resource) {
                crate::resource::DEPTH_UNORDERED[1].fetch_add(1, Ordering::Relaxed);
            }
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(record.resource);
            Some((texture, record))
        });
        let now = (keys, dsv.as_ref().map(|(texture, record)| (texture.as_raw() as usize, record.key())));
        static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *CACHE.get_or_init(|| std::env::var("VICTORY_BIND_CACHE").map_or(true, |v| v != "0"))
            && self.host_targets.as_ref() == Some(&now)
        {
            return;
        }
        self.host_targets = Some(now);
        let named = crate::list::oracle::naming().then(|| {
            let keys = &self.host_targets.as_ref().map(|t| t.0.clone()).unwrap_or_default();
            (keys.iter().map(|(_, key)| crate::list::oracle::meaning_of(key)).collect::<Vec<_>>(), dsv.as_ref().map(|(_, r)| crate::list::oracle::meaning_of(&r.key())))
        });
        host.output_views(|output| {
            let rtvs: Vec<_> = views.iter().map(|(texture, desc)| output.rtv(*texture, desc.as_ref())).collect();
            let dsv = dsv.map(|(texture, record)| output.dsv(texture, record.depth_desc().as_ref()));
            if let Some((colours, depth)) = &named {
                for (view, title) in rtvs.iter().zip(colours) {
                    crate::list::oracle::name(list, view.ptr as u64, *title, "a target's view");
                }
                if let (Some(view), Some(title)) = (&dsv, depth) {
                    crate::list::oracle::name(list, view.ptr as u64, *title, "a target's view");
                }
            }
            // SAFETY: an open list; the views live through the call.
            unsafe {
                list.list.OMSetRenderTargets(
                    rtvs.len() as u32,
                    (!rtvs.is_empty()).then_some(rtvs.as_ptr()),
                    false,
                    dsv.as_ref().map(std::ptr::from_ref),
                )
            };
        });
    }

    /// Viewports, scissors, the blend factor and the stencil reference: set
    /// on the host list at once, and kept for [`State::replay`].
    pub(crate) fn set_viewports(&mut self, list: &HostList, viewports: &[D3D12_VIEWPORT]) {
        #[cfg(feature = "diagnostics")]
        if let Some(v) = viewports.first() {
            crate::host::spans::viewport(v.Width as u32, v.Height as u32);
        }
        self.viewports.clear();
        self.viewports.extend_from_slice(viewports);
        if self.given.active(std::ptr::from_ref(list) as usize) {
            let skip = self.given.same_viewports(viewports);
            crate::samestate::count(crate::samestate::What::Viewports, skip);
            if skip {
                return;
            }
        }
        crate::draw::viewports(list, viewports);
    }

    pub(crate) fn set_scissors(&mut self, list: &HostList, rects: &[RECT]) {
        self.scissors.clear();
        self.scissors.extend_from_slice(rects);
        if scissor_test() {
            // The experiment: every rectangle the title sets is widened to
            // the largest target there is, so nothing is cut by one. What
            // the listing shows (`op_text`) stays the title's own.
            let full = RECT {
                left: 0,
                top: 0,
                right: 16384,
                bottom: 16384,
            };
            self.give_scissors(list, &vec![full; rects.len()]);
            return;
        }
        self.give_scissors(list, rects);
    }

    /// Scissors onto the host list, unless it has them (`crate::samestate`).
    fn give_scissors(&mut self, list: &HostList, rects: &[RECT]) {
        if self.given.active(std::ptr::from_ref(list) as usize) {
            let skip = self.given.same_scissors(rects);
            crate::samestate::count(crate::samestate::What::Scissors, skip);
            if skip {
                return;
            }
        }
        crate::draw::scissors(list, rects);
    }

    /// Whether the host list has the fixed-function state `same` asks about
    /// already (`crate::samestate`); counted.
    fn given_other(&mut self, list: &HostList, same: impl FnOnce(&mut crate::samestate::Given) -> bool) -> bool {
        if !self.given.active(std::ptr::from_ref(list) as usize) {
            return false;
        }
        let skip = same(&mut self.given);
        crate::samestate::count(crate::samestate::What::Other, skip);
        skip
    }

    pub(crate) fn set_blend_factor(&mut self, list: &HostList, factor: Option<&[f32; 4]>) {
        self.blend = factor.copied();
        if self.given_other(list, |g| g.same_blend(factor)) {
            return;
        }
        crate::draw::blend_factor(list, factor);
    }

    pub(crate) fn set_stencil_ref(&mut self, list: &HostList, reference: u32) {
        self.stencil = Some(reference);
        if self.given_other(list, |g| g.same_stencil(reference)) {
            return;
        }
        crate::draw::stencil_ref(list, reference);
    }

    pub(crate) fn set_depth_bounds(&mut self, list: &HostList, min: f32, max: f32) {
        self.depth_bounds = Some([min, max]);
        if self.given_other(list, |g| g.same_bounds(min, max)) {
            return;
        }
        crate::draw::depth_bounds(list, min, max);
    }

    /// `list` is a new host list that continues the title's list (it was
    /// cut at a wait for a memory value, `crate::list::cut`): a new host
    /// list has nothing set, so what the title set so far is set again.
    /// The pipeline, the root signatures and the heaps are set by the next
    /// draw or dispatch (`bind`, which is told here that the host list has
    /// none); root arguments, vertex and index buffers are set by every
    /// draw anyway. The dynamic descriptor slots and the tables made in
    /// them stay: the parts before the cut have not run yet, and they are
    /// given back when the title's list is reset.
    /// shortcut: the render target views are made again from the handles'
    /// descriptors as they are now, not as they were when the title set
    /// the targets (a descriptor rewritten in between names another view).
    pub(crate) fn replay(&mut self, list: &HostList) {
        // (A new host list has none of it.)
        self.given.forget();
        self.host_pipeline = 0;
        self.host_roots = [0; 2];
        self.host_heaps = [0; 2];
        self.host_heaps_set = false;
        self.own_samplers = false;
        // (The new host list keeps nothing yet.)
        self.placed_in[1].store(0, Ordering::Relaxed);
        if self.topology_set {
            self.set_topology(list, self.topology);
        }
        self.host_targets = None;
        if self.targets_set {
            let handles = std::mem::take(&mut self.target_handles);
            self.set_targets(list, &handles, self.depth_handle);
        }
        if !self.viewports.is_empty() {
            crate::draw::viewports(list, &self.viewports);
        }
        if !self.scissors.is_empty() {
            let rects = std::mem::take(&mut self.scissors);
            self.set_scissors(list, &rects);
        }
        if let Some(factor) = self.blend {
            crate::draw::blend_factor(list, Some(&factor));
        }
        if let Some(reference) = self.stencil {
            crate::draw::stencil_ref(list, reference);
        }
        if let Some([min, max]) = self.depth_bounds {
            crate::draw::depth_bounds(list, min, max);
        }
    }

    /// The user-data value of a root argument, as translated shaders read
    /// it: a table's byte offset in its heap, a constant's value.
    fn user_value(&self, compute: bool, slot: u8, root: RootType, dword: u32) -> u32 {
        match (self.roots_ref(compute).get(usize::from(slot)), root) {
            (Some(Root::Table(handle)), RootType::Table) => match self.heap_of(*handle) {
                Some(heap) => (handle - heap.start) as u32,
                None => {
                    once!(
                        handle = format_args!("{handle:#x}"),
                        "descriptor table outside the bound heaps"
                    );
                    0
                }
            },
            (Some(Root::Constants(c)), RootType::Constants) => {
                c.get(dword as usize).copied().unwrap_or(0)
            }
            // The host's own ([`Self::host_word`]): no root argument.
            (_, RootType::Other(_)) => 0,
            _ => {
                once!(
                    slot,
                    ?root,
                    "a shader reads a root argument the title did not set"
                );
                0
            }
        }
    }

    /// A user-data dword the host computes for a translated shader
    /// (`victory_shader::emit::USER_MEMORY_BASE`, `USER_VIEW_ADDRESS`).
    fn host_word(
        &self,
        compute: bool,
        kind: u32,
        slot: u8,
        dword: u32,
        memory: Option<&crate::memory::Ready>,
    ) -> u32 {
        use victory_shader::emit::{USER_MEMORY_BASE, USER_ROOT_ADDRESS, USER_VIEW_ADDRESS, USER_VIEW_BIAS};
        if kind == USER_MEMORY_BASE {
            return memory.map_or(0, |m| m.base);
        }
        // All of every group, unless the dispatch says otherwise.
        if kind == victory_shader::emit::USER_DISPATCH_THREADS_X {
            return 0;
        }
        if kind == victory_shader::emit::USER_GROUP_BASE {
            return 0;
        }
        if kind == USER_ROOT_ADDRESS || kind == USER_ROOT_ADDRESS + 1 {
            return match self.roots_ref(compute).get(usize::from(slot)) {
                Some(&Root::View(address)) if kind == USER_ROOT_ADDRESS => address as u32,
                Some(&Root::View(address)) => (address >> 32) as u32,
                _ => 0,
            };
        }
        if kind == USER_VIEW_BIAS {
            // The view begins on 16 bytes of the copy the address finds
            // (`root_uav`, `root_srv_table`).
            // shortcut: found again here, not taken from the list's slot.
            return match self.roots_ref(compute).get(usize::from(slot)) {
                Some(&Root::View(address)) => crate::shadow::find(address, 1).map_or(0, |s| {
                    // SAFETY: a live buffer.
                    let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                    ((s.gpu(address) - base) & 15) as u32
                }),
                _ => 0,
            };
        }
        if kind != USER_VIEW_ADDRESS && kind != USER_VIEW_ADDRESS + 1 {
            once!(kind, "a shader reads a host value this build does not know");
            return 0;
        }
        let address = self.view_address(compute, slot, dword);
        if address == 0 {
            // The first few say what lies there instead.
            static SAID: AtomicU64 = AtomicU64::new(0);
            if SAID.fetch_add(1, Ordering::Relaxed) < 8 {
                let view = match self.roots_ref(compute).get(usize::from(slot)) {
                    Some(&Root::Table(table)) => crate::descriptor::view(table + u64::from(dword) * 4),
                    _ => None,
                };
                tracing::warn!(slot, dword, ?view, "a shader takes the address of a buffer view that is not there: it reads 0");
            }
        }
        if kind == USER_VIEW_ADDRESS {
            address as u32
        } else {
            (address >> 32) as u32
        }
    }

    /// The title address the view at dword `dword` of the table in root
    /// slot `slot` starts at, 0 without one.
    fn view_address(&self, compute: bool, slot: u8, dword: u32) -> u64 {
        match self.roots_ref(compute).get(usize::from(slot)) {
            Some(&Root::Table(table)) => crate::descriptor::view(table + u64::from(dword) * 4)
                .and_then(|view| crate::descriptor::host::view_address(&view))
                .unwrap_or(0),
            _ => 0,
        }
    }

    /// For a shader that reads title memory by address
    /// ([`crate::memory`]): its directory, fault notes and view slots,
    /// with the pages made ready of the root views the list has set and of
    /// the views whose addresses it takes (`t`: the ray-tracing structures
    /// it walks).
    fn memory_ready(
        &self,
        list: &HostList,
        t: &crate::pipeline::Translated,
        compute: bool,
        use_: crate::memory::Use,
    ) -> Option<crate::memory::Ready> {
        let heap = match self.heaps[0] {
            0 => None,
            h => crate::descriptor::heap(h as This).host(),
        }?;
        let (mut addresses, mut constants) = (Vec::new(), Vec::new());
        // (What it may write: its root views of unordered access.)
        let written: Vec<u64> = t
            .used
            .iter()
            .filter(|u| u.kind == ResourceType::Uav && u.root == RootType::Descriptor)
            .filter_map(|u| match self.roots_ref(compute).get(usize::from(u.slot)) {
                Some(&Root::View(address)) => Some(address),
                _ => None,
            })
            .collect();
        for root in self.roots_ref(compute) {
            match root {
                // (Of a program that only walks structures, the structures'
                // views below: its root views are constants and tables.)
                Root::View(address) if use_ != crate::memory::Use::Reads => addresses.push(*address),
                Root::Constants(values) => constants.extend_from_slice(values),
                _ => {}
            }
        }
        for u in &t.host.user_data {
            if u.root == RootType::Other(victory_shader::emit::USER_VIEW_ADDRESS) {
                addresses.push(self.view_address(compute, u.slot, u.dword));
            }
        }
        crate::memory::ready(list, heap, &addresses, &written, &constants, use_, t.threads)
    }

    /// The bound heap holding `handle`.
    fn heap_of(&self, handle: u64) -> Option<&'static crate::descriptor::Heap> {
        self.heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| h.index(handle).is_some())
    }

    /// Brings the host list up to date for a draw; false if the draw cannot
    /// run on the host.
    fn prepare(&mut self, list: &HostList, indexed: bool) -> bool {
        self.prepare_for(list, indexed, false)
    }

    /// As [`State::prepare`], for draws (`mesh` false) or mesh dispatches.
    fn prepare_for(&mut self, list: &HostList, indexed: bool, mesh: bool) -> bool {
        let _open = crate::bindsplit::open(false);
        let ran = self.prepare_parts(list, indexed, mesh);
        if !ran {
            crate::bindsplit::count(crate::bindsplit::Count::Failed, 1);
        }
        ran
    }

    fn prepare_parts(&mut self, list: &HostList, indexed: bool, mesh: bool) -> bool {
        use crate::bindsplit::{Count, Part, lap};
        #[cfg(feature = "diagnostics")]
        if crate::pipeline::is_skipped(self.pipeline as This) {
            return false;
        }
        let Some(p) = self.host() else {
            return false;
        };
        if p.compute || p.mesh != mesh {
            once!(mesh, "a draw or mesh dispatch with another kind of pipeline");
            return false;
        }
        if p.rects && self.topology != RECTANGLES {
            // Its geometry stage would turn each triangle into a rectangle.
            once!("a rectangle pipeline drawn with another topology");
        }
        if !self.bind(list, p, false) {
            return false;
        }
        let l = &list.list;
        // What the list has already (`crate::samestate`): the views of the
        // slots the layout reads, while nothing their refreshes depend on
        // changed.
        let filter = self.given.active(std::ptr::from_ref(list) as usize);
        let vertex_key = filter.then(|| {
            let mut views = [(0u64, 0u32, 0u32); 32];
            for (slot, (key, v)) in views.iter_mut().zip(&self.vertex).enumerate() {
                if p.slots & 1 << slot != 0 {
                    *key = (v.address, v.size, v.stride);
                }
            }
            (p.slots, views)
        });
        let vertex_same = vertex_key.is_some_and(|(slots, views)| {
            self.given.vertex_is(&crate::samestate::VertexKey { slots, views, writes: list.writes(), cards: crate::cardonly::promotions() })
        });
        crate::samestate::count(crate::samestate::What::Vertex, vertex_same);
        // Vertex buffers the input layout reads.
        let mut views = [D3D12_VERTEX_BUFFER_VIEW::default(); 32];
        let mut count = 0;
        for (slot, (view, &v)) in views.iter_mut().zip(&self.vertex).enumerate() {
            if vertex_same {
                break;
            }
            if p.slots & 1 << slot == 0 {
                continue;
            }
            count = slot + 1;
            if v.address == 0 || v.size == 0 {
                continue;
            }
            let Some(shadow) = crate::shadow::find_any(v.address, u64::from(v.size)) else {
                continue;
            };
            #[cfg(feature = "diagnostics")]
            crate::bufmap::reading(crate::bufmap::Read::Vertex);
            shadow.refresh(list, v.address, u64::from(v.size));
            *view = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: shadow.gpu(v.address),
                SizeInBytes: v.size.min(u32::try_from(shadow.left(v.address)).unwrap_or(u32::MAX)),
                StrideInBytes: v.stride,
            };
        }
        if count > 0 && crate::bindsplit::on() {
            self.seen.list(list.life());
            let mut words = [0u32; 32 * 4];
            for (w, v) in words.chunks_exact_mut(4).zip(&views[..count]) {
                w.copy_from_slice(&[v.BufferLocation as u32, (v.BufferLocation >> 32) as u32, v.SizeInBytes, v.StrideInBytes]);
            }
            crate::bindsplit::count(Count::Vertex, 1);
            if self.seen.vertex(crate::bindsplit::hash_words(&words[..count * 4])) {
                crate::bindsplit::count(Count::VertexSame, 1);
            }
        }
        // SAFETY: an open list; the views name live host buffers.
        unsafe {
            if count > 0 {
                l.IASetVertexBuffers(0, Some(&views[..count]));
            }
        }
        lap(Part::Vertex);
        if let Some((slots, views)) = vertex_key
            && !vertex_same
        {
            self.given.vertex_given(crate::samestate::VertexKey { slots, views, writes: list.writes(), cards: crate::cardonly::promotions() });
        }
        let index_key = |v: IndexView| ((v.address, v.size, v.format), list.writes(), crate::cardonly::promotions());
        if indexed && filter && self.given.index_is(index_key(self.index)) {
            crate::samestate::count(crate::samestate::What::Index, true);
        } else if indexed {
            crate::samestate::count(crate::samestate::What::Index, false);
            let v = self.index;
            let Some(shadow) = crate::shadow::find_any(v.address, u64::from(v.size)) else {
                return false;
            };
            #[cfg(feature = "diagnostics")]
            crate::bufmap::reading(crate::bufmap::Read::Index);
            shadow.refresh(list, v.address, u64::from(v.size));
            let view = D3D12_INDEX_BUFFER_VIEW {
                BufferLocation: shadow.gpu(v.address),
                SizeInBytes: v.size.min(u32::try_from(shadow.left(v.address)).unwrap_or(u32::MAX)),
                Format: DXGI_FORMAT(v.format as i32),
            };
            if crate::bindsplit::on() {
                self.seen.list(list.life());
                crate::bindsplit::count(Count::Index, 1);
                let words = [view.BufferLocation as u32, (view.BufferLocation >> 32) as u32, view.SizeInBytes, view.Format.0 as u32];
                if self.seen.index(crate::bindsplit::hash_words(&words)) {
                    crate::bindsplit::count(Count::IndexSame, 1);
                }
            }
            // SAFETY: an open list; the view names a live host buffer.
            unsafe { l.IASetIndexBuffer(Some(&view)) };
            if filter {
                self.given.index_given(index_key(v));
            }
        }
        lap(Part::Index);
        let epoch = crate::bindsplit::on().then(|| list.epoch());
        const RENDER_TARGET: u32 = 0x4;
        for &t in &self.targets {
            crate::list::ensure_state(list, t as This, RENDER_TARGET);
        }
        if self.depth != 0 {
            // A depth texture shaders also write: what they wrote, first.
            list.twin_use(self.depth as This, false, true);
            // A view that writes neither plane keeps the texture readable:
            // the depth read state, together with the shader read states
            // if this draw's shaders read the same texture (the write state
            // put it out of the state those views need, and a move to it
            // and back for every such draw).
            let state = if self.depth_state == DEPTH_READ {
                let (tested, read) = TESTED_DEPTH.get();
                if read && tested == self.depth {
                    DEPTH_READ | SHADER_RESOURCE
                } else {
                    DEPTH_READ
                }
            } else {
                DEPTH_WRITE
            };
            crate::list::ensure_state(list, self.depth as This, state);
        }
        if epoch.is_some_and(|e| e != list.epoch()) {
            crate::bindsplit::count(Count::TargetsMoved, 1);
        }
        lap(Part::Targets);
        true
    }

    /// A descriptor a shader reads through a table: its host slot made if
    /// it changed, constant data copied, textures made readable.
    /// What draws and dispatches share: heaps, our root signature, the
    /// pipeline, and per stage the user data, root views and the
    /// descriptors its tables hold.
    /// False if the draw or dispatch must not run: a root SRV it reads
    /// could not be given a view.
    pub(crate) fn bind(&mut self, list: &HostList, p: &HostPipeline, compute: bool) -> bool {
        let _open = crate::bindsplit::open(compute);
        if crate::bindsplit::on() {
            self.seen.list(list.life());
        }
        let ran = self.bind_parts(list, p, compute);
        if !ran {
            crate::bindsplit::count(crate::bindsplit::Count::Failed, 1);
        }
        ran
    }

    fn bind_parts(&mut self, list: &HostList, p: &HostPipeline, compute: bool) -> bool {
        use crate::bindsplit::{Part, lap};
        // (`VICTORY_BUFFER_MAP`: whose shaders declare the writes below.)
        #[cfg(feature = "diagnostics")]
        let _by = crate::bufmap::by(&p.name);
        let l = &list.list;
        // Textures picked by index, before anything asks for them.
        self.early_textures(list, p, compute);
        if crate::host::walls_trace() {
            self.walls_census(p, compute);
        }
        lap(Part::Early);
        // A list without a view heap: one of the title's for the views the
        // host itself puts into heap slots.
        if self.heaps[0] == 0
            && p.stages.iter().any(|s| !s.root_uavs.is_empty() || !s.root_srvs.is_empty())
            && let Some(heap) = crate::descriptor::lent_heap()
        {
            once!("a dispatch without a view heap that needs one gets the title's");
            self.heaps[0] = heap;
        }
        // Heaps first: a root signature with directly indexed heaps must be
        // set after them, with both a view heap and a sampler heap bound.
        // (`VICTORY_FALLBACK_HEAPS=1`, codec-d/cool_fox 641835a4: a host
        // heap of one slot for one the title did not set; else only those it
        // set, as before.)
        let fallback = crate::host::fallback_heaps();
        // Heap samplers of a fixed layout need a whole sampler heap on the host list: the
        // title's, or ours where the list has none (also none with a host heap, whichever of the
        // two places the title named it in).
        let heap_samplers = p.stages.iter().any(|s| !s.sampler_slots.is_empty());
        if (fallback && !self.host_heaps_set) || self.host_heaps != self.heaps || heap_samplers && !self.own_samplers {
            let mut view_heap: Option<ID3D12DescriptorHeap> = None;
            let mut sampler_heap: Option<ID3D12DescriptorHeap> = None;
            for &h in &self.heaps {
                if h == 0 {
                    continue;
                }
                let title_heap = crate::descriptor::heap(h as This);
                if let Some(host_heap) = title_heap.host() {
                    if title_heap.samplers() {
                        sampler_heap = Some(host_heap.heap.clone());
                    } else {
                        view_heap = Some(host_heap.heap.clone());
                    }
                }
            }
            if fallback && view_heap.is_none() {
                view_heap = crate::host::host().and_then(|h| h.fallback_view_heap().cloned());
            }
            // (`own_samplers`: the host list has a sampler heap with our block, the title's or ours.)
            self.own_samplers = sampler_heap.is_some();
            if heap_samplers && sampler_heap.is_none() {
                sampler_heap = crate::rootlayout::own_sampler_heap().cloned();
                self.own_samplers = sampler_heap.is_some();
                if !self.own_samplers {
                    once!("a fixed root layout's heap samplers without a sampler heap: the draw is dropped");
                    return false;
                }
            } else if fallback && sampler_heap.is_none() {
                sampler_heap = crate::host::host().and_then(|h| h.fallback_sampler_heap().cloned());
            }
            let mut heaps: Vec<Option<ID3D12DescriptorHeap>> = Vec::with_capacity(2);
            if let Some(h) = view_heap {
                list.keep(&h);
                heaps.push(Some(h));
            }
            if let Some(h) = sampler_heap {
                list.keep(&h);
                heaps.push(Some(h));
            }
            if !heaps.is_empty() {
                // SAFETY: an open list and shader-visible heaps.
                unsafe { l.SetDescriptorHeaps(&heaps) };
                crate::bindsplit::count(crate::bindsplit::Count::Heaps, 1);
            }
            self.host_heaps = self.heaps;
            self.host_heaps_set = true;
            self.host_roots = [0; 2];
            self.seen.root(0);
        }
        lap(Part::Heaps);
        // The depth target a draw only tests, for the views of it that the
        // draw's shaders read (`readable`).
        let tested = if !compute && self.depth_state == DEPTH_READ {
            self.depth
        } else {
            0
        };
        TESTED_DEPTH.set((tested, false));
        let root = p.root.as_raw() as usize;
        // What the host list has of the graphics root arguments
        // (`crate::samestate`); compute is left alone.
        // (Not for a fixed root layout: `self.sent` is its filter.)
        let filter = p.fixed.is_none() && !compute && self.given.active(std::ptr::from_ref(list) as usize);
        crate::rootlayout::count(
            if p.fixed.is_some() { crate::rootlayout::Count::FixedBinds } else { crate::rootlayout::Count::PipelineBinds },
            1,
        );
        if self.host_roots[usize::from(compute)] != root {
            crate::rootlayout::count(crate::rootlayout::Count::HostSignatures, 1);
            // A new root signature: the host list has none of its arguments.
            if let Some(fixed) = &p.fixed {
                self.sent[usize::from(compute)].reset(root, fixed.layout.params.len());
            }
            if filter {
                self.given.root_set(root);
            }
            // SAFETY: an open list and a live root signature.
            unsafe {
                if compute {
                    l.SetComputeRootSignature(&p.root);
                } else {
                    l.SetGraphicsRootSignature(&p.root);
                }
            }
            self.host_roots[usize::from(compute)] = root;
            crate::bindsplit::count(crate::bindsplit::Count::Signatures, 1);
            if !compute {
                self.seen.root(root);
            }
        } else {
            crate::bindsplit::count(crate::bindsplit::Count::SignaturesKept, 1);
        }
        // By host object: a title pipeline released and another made at its
        // address is another host pipeline (the list keeps the old one).
        if self.host_pipeline != p.pso.as_raw() as usize {
            // SAFETY: an open list and a live pipeline.
            unsafe { l.SetPipelineState(&p.pso) };
            self.host_pipeline = p.pso.as_raw() as usize;
            // The title may release the pipeline before it submits the list.
            list.bind_pipeline(&p.name, &p.pso, &p.root);
            crate::bindsplit::count(crate::bindsplit::Count::Pipelines, 1);
        } else {
            crate::bindsplit::count(crate::bindsplit::Count::PipelinesKept, 1);
        }
        lap(Part::Signature);
        for (place, stage) in p.stages.iter().enumerate() {
            let t = stage.translated();
            STORES.set(t.stores);
            if t.stores && crate::picked::on() && crate::picked::picks(&stage.shader, &t.picks) {
                crate::picked::runs_in(list);
            }
            // (Tables for their views alone, while that is on: `crate::rootcb`.)
            let plan = match &t.rooted {
                Some(rooted) if crate::rootcb::tables_on() => rooted,
                // (`VICTORY_TITLE_ROOTS_CBV`: a title-roots translation has one only then.)
                Some(rooted) if stage.titled && crate::toggled!("VICTORY_ROOT_TABLES") => rooted,
                _ => &t.tables,
            };
            // Whether nothing of these tables is per bind, so that a walk
            // before with the same inputs may be taken (`crate::bindsplit`).
            let plain = !compute
                && !t.stores
                && stage.shader.ambient.is_none()
                && stage.shader.probe.is_none()
                && !plan.groups.iter().any(|g| g.has_cbv || g.has_uav)
                && !crate::bindholders::used()
                && !crate::tablefill::used();
            let made = self.stage_tables(list, place, plan, compute, plain);
            // (For the oracle, on a list it compares: each table made for the
            // draw by the title records it was made from.)
            let made_meanings: Vec<(u8, u64)> = if crate::list::oracle::armed(list) {
                made.iter().map(|&(slot, _)| (slot, self.table_meaning(compute, slot, plan))).collect()
            } else {
                Vec::new()
            };
            STORES.set(true);
            if made.iter().any(|m| m.1 == u32::MAX) {
                once!("a draw whose descriptor table found no free slots is dropped");
                return false;
            }
            if stage.shader.ambient.is_some() || stage.shader.probe.is_some() {
                self.ambient_tables.clear();
                self.ambient_tables.extend(made.iter().copied());
            }
            // What the shader stores through root views and raw addresses is
            // copied back into title memory afterwards.
            let writes = (t.stores || !write_skip())
                && !crate::pipeline::builder_quarantined(self.pipeline as This);
            // Title memory by address: what the shader finds it by.
            let memory = if t.host.root_srvs.contains(&victory_shader::emit::SLOT_MEMORY) {
                // Only through a store by address: what it stores through
                // views is declared with them.
                let use_ = if crate::pipeline::is_builder(self.pipeline as This) || writes && t.stores_by_address {
                    crate::memory::Use::Builds { back: writes }
                } else {
                    crate::memory::Use::Reads
                };
                let Some(ready) = self.memory_ready(list, t, compute, use_) else {
                    once!("a shader that reads title memory by address without a view heap to hold its views: the draw is dropped");
                    return false;
                };
                Some(ready)
            } else {
                None
            };
            lap(Part::Memory);
            if let Some(fixed) = &p.fixed {
                // The title's parameters and our words: only what the host list lacks.
                self.fixed_words(list, compute, stage, &fixed.layout, &made, &made_meanings, memory.as_ref());
            } else if let Some((param, dwords)) = stage.user_data {
                // (A root signature holds 64 dwords.)
                let mut room = [0u32; 64];
                let mut more = Vec::new();
                let values: &mut [u32] = match room.get_mut(..dwords as usize) {
                    Some(values) => values,
                    None => {
                        more.resize(dwords as usize, 0);
                        &mut more
                    }
                };
                // (For the oracle: the words that are the list's own.)
                let mut own_words: Vec<(usize, &'static str)> = Vec::new();
                let mut told_words: Vec<(usize, u64)> = Vec::new();
                for u in &t.host.user_data {
                    if let RootType::Other(kind) = u.root {
                        values[u.index as usize] =
                            self.host_word(compute, kind, u.slot, u.dword, memory.as_ref());
                        if crate::list::oracle::naming()
                            && let Some(what) = own_word(kind)
                        {
                            own_words.push((u.index as usize, what));
                        }
                        continue;
                    }
                    let fresh = made
                        .iter()
                        .find(|m| m.0 == u.slot && u.root == RootType::Table);
                    if fresh.is_some() && crate::list::oracle::naming() {
                        match made_meanings.iter().find(|m| m.0 == u.slot) {
                            Some(&(_, meaning)) => told_words.push((u.index as usize, meaning)),
                            None => own_words.push((u.index as usize, "a table's place made for the draw")),
                        }
                    }
                    values[u.index as usize] = match fresh {
                        Some(&(_, offset)) => offset,
                        None => self.user_value(compute, u.slot, u.root, u.dword),
                    };
                }
                #[cfg(feature = "diagnostics")]
                {
                    self.user.clear();
                    self.user.extend_from_slice(values);
                }
                let skip = filter && self.given.same_words(param, values);
                crate::samestate::count(crate::samestate::What::Constants, skip);
                if compute || !skip {
                    crate::rootlayout::count(crate::rootlayout::Count::HostConstants, 1);
                    self.seen_words(compute, param, values);
                }
                if compute || !skip {
                    // (The tap writes the call down as parameter, count, offset, values.)
                    for (index, kind) in own_words {
                        crate::list::oracle::name_word(list, 3 + index, kind);
                    }
                    for (index, meaning) in told_words {
                        crate::list::oracle::name_word_as(list, 3 + index, meaning, "a table made for the draw, by its title records");
                    }
                }
                // SAFETY: an open list; `values` covers the parameter.
                unsafe {
                    if compute {
                        l.SetComputeRoot32BitConstants(param, dwords, values.as_ptr().cast(), 0);
                    } else if !skip {
                        l.SetGraphicsRoot32BitConstants(param, dwords, values.as_ptr().cast(), 0);
                    }
                }
            }
            lap(Part::Words);
            // Tables' constant buffers as root views (`crate::rootcb`).
            if !stage.table_cbvs.is_empty() {
                // (A fixed layout's are raw root views: `VICTORY_TITLE_ROOTS_CBV`.)
                let raw = stage.titled || victory_shader::emit::table_constants_raw();
                for (c, param) in &stage.table_cbvs {
                    let Some(gpu) = self.table_constant(list, compute, c, raw) else {
                        once!("a draw whose constant buffer found no memory for its copy is dropped");
                        return false;
                    };
                    let in_owned = OWNED_READ.replace((0, 0));
                    let skip = filter && self.given.same_address(*param, u8::from(raw), gpu);
                    crate::samestate::count(crate::samestate::What::OwnViews, skip);
                    if skip || (stage.titled && !self.send_view(compute, *param, gpu)) {
                        continue;
                    }
                    if stage.titled {
                        crate::rootlayout::count(crate::rootlayout::Count::TableViews, 1);
                        if PLACED_VIEW.replace(false) {
                            crate::rootlayout::count(crate::rootlayout::Count::TableViewsInPlace, 1);
                        }
                    }
                    crate::list::oracle::name(list, gpu, TABLE_CONSTANT_AT.get(), "a table's constant buffer");
                    // Bound in the owned buffer itself: the host list reads these bytes of it
                    // from here on, and the owned buffer puts up what it is told the list reads
                    // ahead of the list's submission. Once for a view the host list is given
                    // (a view it has already was told when it was sent).
                    if in_owned.1 != 0 {
                        crate::ownbuf::read_by(list, in_owned.0, in_owned.1);
                        crate::rootlayout::count(crate::rootlayout::Count::TableViewsOwned, 1);
                    }
                    if !stage.titled {
                        self.seen_view(compute, *param, gpu);
                    }
                    // SAFETY: an open list; the address is in memory the list holds.
                    unsafe {
                        match (compute, raw) {
                            (false, false) => l.SetGraphicsRootConstantBufferView(*param, gpu),
                            (false, true) => l.SetGraphicsRootShaderResourceView(*param, gpu),
                            (true, false) => l.SetComputeRootConstantBufferView(*param, gpu),
                            (true, true) => l.SetComputeRootShaderResourceView(*param, gpu),
                        }
                    }
                }
            }
            if let Some((param, rest)) = &stage.table_cbv_rest
                && !self.table_constants_rest(list, compute, *param, rest)
            {
                once!("a draw whose constant buffers' table found no slots is dropped");
                return false;
            }
            lap(Part::TableViews);
            for (views, srv) in [(&stage.root_cbvs, false), (&stage.root_srvs, true)] {
                for &(slot, param) in views {
                    if srv && slot == victory_shader::emit::SLOT_MEMORY {
                        // Ours: the directory of title memory by address.
                        if let Some(m) = &memory {
                            let skip = filter && self.given.same_address(param, 1, m.directory);
                            crate::samestate::count(crate::samestate::What::OwnViews, skip);
                            if skip || !self.send_view(compute, param, m.directory) {
                                continue;
                            }
                            // SAFETY: an open list; the directory lives as
                            // long as the process and the list holds it.
                            unsafe {
                                if compute {
                                    l.SetComputeRootShaderResourceView(param, m.directory);
                                } else {
                                    l.SetGraphicsRootShaderResourceView(param, m.directory);
                                }
                            }
                        }
                        continue;
                    }
                    if srv && slot == victory_shader::emit::SLOT_STRIDES {
                        // Ours, not the title's: the shader picks buffers
                        // from the view heap by an index it computes.
                        match self.heap_buffers(list) {
                            Some(gpu) if filter && self.given.same_address(param, 1, gpu) => {
                                crate::samestate::count(crate::samestate::What::OwnViews, true);
                            }
                            Some(gpu) if !self.send_view(compute, param, gpu) => {}
                            // SAFETY: an open list; the table lives as long
                            // as the heap the list holds.
                            Some(gpu) => unsafe {
                                crate::samestate::count(crate::samestate::What::OwnViews, false);
                                if compute {
                                    l.SetComputeRootShaderResourceView(param, gpu);
                                } else {
                                    l.SetGraphicsRootShaderResourceView(param, gpu);
                                }
                            },
                            None => once!("a shader picks buffers from a view heap that is not set"),
                        }
                        continue;
                    }
                    let tabled = srv && crate::pipeline::host::bounded_root_srvs();
                    let Some(&Root::View(address)) = self.roots_ref(compute).get(usize::from(slot))
                    else {
                        once!(slot, "a shader reads a root view the title did not set");
                        // A table left unset is undefined: a null view.
                        if tabled && !self.root_srv_table(list, None, param, compute, false) {
                            return false;
                        }
                        continue;
                    };
                    // The shader adds the bytes a raw view begins early by.
                    let biased = srv
                        && t.host.user_data.iter().any(|u| {
                            u.slot == slot
                                && u.root == RootType::Other(victory_shader::emit::USER_VIEW_BIAS)
                        });
                    if tabled {
                        if !self.root_srv_table(list, Some(address), param, compute, biased) {
                            return false;
                        }
                        continue;
                    }
                    // Given already, and nothing its refresh depends on changed.
                    if filter
                        && !biased
                        && self.given.title_view(param, address, srv, list.writes(), crate::cardonly::promotions()).is_some()
                    {
                        crate::samestate::count(crate::samestate::What::TitleViews, true);
                        continue;
                    }
                    crate::samestate::count(crate::samestate::What::TitleViews, false);
                    let Some((mut gpu, lasting)) = root_view_at(list, address, srv) else {
                        continue;
                    };
                    if filter {
                        let (writes, cards) = (list.writes(), crate::cardonly::promotions());
                        self.given.title_view_given(param, lasting && !biased, address, srv, writes, cards, gpu);
                    }
                    if biased {
                        gpu -= u64::from(self.host_word(
                            compute,
                            victory_shader::emit::USER_VIEW_BIAS,
                            slot,
                            0,
                            None,
                        ));
                    }
                    if !self.send_view(compute, param, gpu) {
                        continue;
                    }
                    crate::list::oracle::name(list, gpu, address, "a root view");
                    // SAFETY: an open list; the address is in live memory.
                    unsafe {
                        match (compute, srv) {
                            (false, false) => l.SetGraphicsRootConstantBufferView(param, gpu),
                            (false, true) => l.SetGraphicsRootShaderResourceView(param, gpu),
                            (true, false) => l.SetComputeRootConstantBufferView(param, gpu),
                            (true, true) => l.SetComputeRootShaderResourceView(param, gpu),
                        }
                    }
                }
            }
            lap(Part::RootViews);
            for &(slot, param) in &stage.root_uavs {
                if slot == victory_shader::emit::SLOT_FAULTS {
                    // Ours: where shaders note the pages they found empty.
                    if let Some(m) = &memory {
                        let skip = filter && self.given.same_address(param, 2, m.faults);
                        crate::samestate::count(crate::samestate::What::OwnViews, skip);
                        if skip || !self.send_view(compute, param, m.faults) {
                            continue;
                        }
                        // SAFETY: an open list; the buffer lives as long as
                        // the process and the list holds it.
                        unsafe {
                            if compute {
                                l.SetComputeRootUnorderedAccessView(param, m.faults);
                            } else {
                                l.SetGraphicsRootUnorderedAccessView(param, m.faults);
                            }
                        }
                    }
                    continue;
                }
                let address = match self.roots_ref(compute).get(usize::from(slot)) {
                    Some(&Root::View(address)) => Some(address),
                    _ => {
                        once!(slot, "a shader writes through a root view the title did not set");
                        None
                    }
                };
                if !self.root_uav(list, address, param, compute, writes) {
                    return false;
                }
            }
            lap(Part::RootUavs);
        }
        // Depth textures it writes through unordered access: their colour
        // twins hold what they lack from here on.
        list.twins_written();
        lap(Part::Targets);
        true
    }

    /// The constant buffer a shader reads through the register `c`
    /// (`crate::rootcb`): where the title's table has it now, and its size
    /// (nothing: no constant buffer lies there).
    fn table_constant_at(&self, compute: bool, c: &victory_shader::emit::TableCbv) -> (u64, u32) {
        use crate::rootcb::{Count, count};
        count(Count::Bound);
        let view = match self.roots_ref(compute).get(usize::from(c.slot)) {
            Some(&Root::Table(table)) => match self.constant_from_run(table, c.descriptor) {
                Some(view) => view,
                None => crate::descriptor::view(table + u64::from(c.descriptor) * 32),
            },
            _ => None,
        };
        let (address, size) = match view {
            Some(View::Constant(address, size)) => (address, size),
            _ => {
                count(Count::Missing);
                (0, 0)
            }
        };
        if c.bytes > size && size > 0 {
            count(Count::Short);
        }
        (address, size)
    }

    /// The view the run of the table at `table` has at slot `k`
    /// (`crate::bindholders`, with `VICTORY_BIND_NO_COMPARE`: the run kept
    /// for the table's address is the table): what the fill left there, from
    /// the record's words the run kept, with no read of the table. `None`: no
    /// run to take it from (the table is read, as before).
    ///
    /// A table's constant buffers are asked one after another, and a table's
    /// run is the same for them all: it is looked up once (kept while the
    /// frame is the same and no run was replaced after its fill).
    fn constant_from_run(&self, table: u64, k: u32) -> Option<Option<View>> {
        if !(crate::bindholders::used() && crate::bindholders::no_compare()) {
            return None;
        }
        let (frame, replaced) = (crate::frame::current(), crate::bindholders::runs_replaced());
        let mut kept = self.constant_run.borrow_mut();
        // (A run of a table our device has written since is taken again.)
        if !matches!(&*kept, Some((t, f, r, run)) if (*t, *f, *r) == (table, frame, replaced) && !run.as_ref().is_some_and(|run| run.behind())) {
            *kept = Some((table, frame, replaced, crate::bindholders::run(table)));
        }
        let run = kept.as_ref()?.3.as_ref()?;
        // (Written since, and not made up again: the table's record is read.)
        if run.behind() {
            return None;
        }
        let view = crate::descriptor::view_of(run.slots.get(k as usize)?.words);
        // The check: the table's record now names the same view.
        #[cfg(feature = "diagnostics")]
        if crate::bindholders::check() {
            let there = crate::descriptor::view(table + u64::from(k) * 32);
            if there != view {
                crate::bindholders::count(crate::bindholders::Count::ConstantDiffers, 1);
                return Some(there);
            }
        }
        crate::bindholders::count(crate::bindholders::Count::ConstantFromRun, 1);
        Some(view)
    }

    /// The host address a root view of the constant buffer `c` is bound to:
    /// where the card has the title's bytes, if someone told of such a place
    /// (`crate::rootcb::placed`: with `raw` any address on 4 bytes will do),
    /// else a copy of them in the list's memory, filled when it is submitted.
    fn table_constant(&self, list: &HostList, compute: bool, c: &victory_shader::emit::TableCbv, raw: bool) -> Option<u64> {
        let (address, size) = self.table_constant_at(compute, c);
        // (For the oracle: what the address bound stands for.)
        TABLE_CONSTANT_AT.set(address);
        // `VICTORY_CONSTANTS_TABLE`: one of the title's constants tables that lie in a buffer of
        // ours in card memory is bound there; its bytes come by the card's copy at its place
        // in the list (`crate::consttable`).
        if let Some(at) = crate::consttable::bind(address, size, c.bytes, raw) {
            crate::rootcb::count(crate::rootcb::Count::Placed);
            PLACED_VIEW.set(false);
            OWNED_READ.set((0, 0));
            return Some(at);
        }
        // `VICTORY_CONSTANTS_IN_PLACE` with the redirect: the title's graphics buffer is the
        // mapping of a buffer of ours in card memory, so bytes of the title's in it are bound
        // at the card address of their first byte (a raw view, on any 4 bytes): no copy for
        // the list, no fill at its submission, nothing told and nothing kept (`B` stands for
        // good and the title writes it itself).
        if crate::constplace::on()
            && let crate::constplace::Place::Card(at) =
                crate::constplace::decide(crate::constplace::buffer(address, u64::from(size)), address, size, c.bytes, raw)
        {
            crate::rootcb::count(crate::rootcb::Count::Placed);
            crate::constplace::bound(address, size);
            PLACED_VIEW.set(false);
            OWNED_READ.set((0, 0));
            return Some(at);
        }
        // Not where the program reads past the title's view (the copy is as long as the
        // program reads): neither of the two places below.
        let whole = raw && size > 0 && c.bytes <= size;
        // The title's graphics buffer as a buffer of ours (`crate::ownbuf`, `B`): where it has
        // the bytes, if it is there and they lie in it.
        let owned = if whole { crate::rootlayout::in_owned(address, u64::from(size)) } else { None };
        OWNED_READ.set((0, 0));
        // `VICTORY_TITLE_ROOTS_CBV_OWN`: bound in `B` itself, on any 4 bytes: no copy for the
        // list, no fill at its submission, nothing to keep (`B` stands for good). What the list
        // reads there is told to the owned buffer by the caller when it sends the view.
        if let Some(at) = owned
            && at.is_multiple_of(4)
            && crate::rootlayout::table_views_owned()
        {
            crate::rootcb::count(crate::rootcb::Count::Placed);
            PLACED_VIEW.set(false);
            OWNED_READ.set((address, u64::from(size)));
            return Some(at);
        }
        // `VICTORY_TITLE_ROOTS_CBV_PLACE`: the title's bytes where a host buffer has them in
        // place (renderer port 1's memory), on any 4 bytes: no copy. (Not in `B`, which shows
        // itself as a buffer in place: that is the switch above.)
        if whole && owned.is_none() && crate::rootlayout::table_views_in_place() {
            // In the buffer the list's last such view lay in (the title's constants are one
            // region in place): the address is worked out; the list keeps the buffer already.
            let [start, len, gpu] = self.placed_in.each_ref().map(|a| a.load(Ordering::Relaxed));
            if let Some(at) = crate::rootlayout::placed_at((start, len, gpu), address, u64::from(size)) {
                crate::rootcb::count(crate::rootcb::Count::Placed);
                PLACED_VIEW.set(true);
                return Some(at);
            }
            if let Some(shadow) = crate::shadow::find(address, u64::from(size))
                && shadow.in_place()
                && shadow.gpu(address).is_multiple_of(4)
            {
                // (Keeps the buffer for the list until it is reset; in place nothing is copied.)
                shadow.refresh(list, address, u64::from(size));
                let (start, len) = shadow.span();
                self.placed_in[0].store(start, Ordering::Relaxed);
                self.placed_in[2].store(shadow.gpu(start), Ordering::Relaxed);
                self.placed_in[1].store(len, Ordering::Relaxed);
                crate::rootcb::count(crate::rootcb::Count::Placed);
                PLACED_VIEW.set(true);
                return Some(shadow.gpu(address));
            }
        }
        PLACED_VIEW.set(false);
        if size > 0
            && c.bytes <= size
            && let Some((buffer, gpu)) = crate::rootcb::placed(address, size.max(c.bytes), raw, crate::frame::current())
        {
            list.keep(&buffer);
            crate::rootcb::count(crate::rootcb::Count::Placed);
            return Some(gpu);
        }
        if !crate::constplace::asked() {
            return list.root_constants(address as *const u8, size, c.bytes);
        }
        // `VICTORY_CONSTANTS_READ_LENGTH`: the copy takes no more of the title's bytes than the
        // program reads at offsets its code names (the list's key of a copy holds that length,
        // so a copy made at another length is not taken for it). What stays a copy is counted
        // by where its bytes lie.
        let take = crate::constplace::copy_length(size, c.bytes, !c.dynamic, crate::constplace::read_length());
        let (gpu, fresh) = list.root_constants_fresh(address as *const u8, take, c.bytes)?;
        crate::constplace::copied(address, size, c.bytes, raw, crate::constplace::Kind::Root, fresh, take);
        Some(gpu)
    }

    /// Binds the constant buffers `rest` (those read at offsets the program
    /// computes, and those that found no room as root views) as one table of
    /// views in dynamic slots of the bound view heap, each of a copy as
    /// [`State::table_constant`] makes it and as long as the title's view says
    /// the buffer is. Made once for the list while they show the same buffers
    /// and the list has not written title memory since. False: no heap or no
    /// slots.
    fn table_constants_rest(
        &mut self,
        list: &HostList,
        compute: bool,
        param: u32,
        rest: &[victory_shader::emit::TableCbv],
    ) -> bool {
        use std::hash::Hasher;
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some((heap, host)) = heap.and_then(|h| Some((h, h.host()?))) else {
            return false;
        };
        let mut shown = [(0u64, 0u32); victory_shader::emit::TABLE_CBV_MOST];
        let mut key = crate::host::AddressHash::default();
        key.write_usize(rest.as_ptr() as usize);
        key.write_usize(std::ptr::from_ref(heap) as usize);
        key.write_u64(list.epoch());
        for (c, shown) in rest.iter().zip(&mut shown) {
            crate::rootcb::count(crate::rootcb::Count::Rest);
            *shown = self.table_constant_at(compute, c);
            key.write_u64(shown.0);
            key.write_u32(shown.1);
        }
        let first = match self.rest_tables.get(&key.finish()) {
            Some(&first) => {
                crate::rootcb::add(crate::rootcb::Count::Again, rest.len() as u64);
                first
            }
            None => {
                let Some(first) = self.reserve_dynamic(heap, host, rest.len() as u32) else {
                    return false;
                };
                let raw = victory_shader::emit::table_constants_raw();
                for (k, (c, &(address, size))) in rest.iter().zip(&shown).enumerate() {
                    let index = first + k as u32;
                    // `VICTORY_CONSTANTS_IN_PLACE`: the slot views the title's bytes in the
                    // title's buffer on the card's mapping itself; nothing is copied.
                    // `VICTORY_CONSTANTS_TABLE`: the slot views a constants table of the
                    // title's in the buffer of ours it lies in.
                    if raw && let Some((buffer, offset)) = crate::consttable::slot(address, size, c.bytes, raw) {
                        host.raw_at(index, &buffer, offset, u64::from(size.next_multiple_of(4)));
                        continue;
                    }
                    if let Some((buffer, offset)) = crate::constplace::slot_source(address, size, c.bytes, raw) {
                        host.raw_at(index, &buffer, offset, u64::from(size.next_multiple_of(4)));
                        crate::constplace::bound(address, size);
                        continue;
                    }
                    // `VICTORY_CONSTANTS_READ_LENGTH`: as in `table_constant`, for a buffer read
                    // only at offsets the code names; one read at an offset the program
                    // computes keeps the view's length. (A table made before the switch changed
                    // holds copies of the other length, which hold what is read as well.)
                    let bounded = !c.dynamic;
                    let take = if crate::constplace::asked() {
                        crate::constplace::copy_length(size, c.bytes, bounded, crate::constplace::read_length())
                    } else {
                        size
                    };
                    let Some((buffer, gpu)) = list.root_constants_held(address as *const u8, take, c.bytes) else {
                        return false;
                    };
                    let kind = if bounded { crate::constplace::Kind::Table } else { crate::constplace::Kind::Computed };
                    crate::constplace::copied(address, size, c.bytes, raw, kind, true, take);
                    let bytes = take.max(c.bytes).max(1);
                    if raw {
                        // SAFETY: a live buffer.
                        let base = unsafe { buffer.GetGPUVirtualAddress() };
                        host.raw_at(index, &buffer, gpu - base, u64::from(bytes.next_multiple_of(256)));
                    } else {
                        host.constant_at(index, &buffer, gpu, bytes);
                    }
                }
                self.rest_tables.insert(key.finish(), first);
                first
            }
        };
        let handle = host.gpu_handle(first);
        self.seen_view(compute, param, handle.ptr);
        // SAFETY: an open list; the slots are in the bound view heap.
        unsafe {
            if compute {
                list.list.SetComputeRootDescriptorTable(param, handle);
            } else {
                list.list.SetGraphicsRootDescriptorTable(param, handle);
            }
        }
        true
    }

    /// Binds a root UAV: a raw unordered access view of the title buffer's
    /// host copy from `address` on, as a one-view table (a null view
    /// without an address, without a host copy shaders can write, or at an
    /// address not on 16 bytes), or as a root descriptor with
    /// `VICTORY_ROOT_SRV_DIRECT=1` (the dispatch is dropped then if there
    /// is nothing to bind). With `writes`, what the shader stored is copied
    /// back into title memory when the list has run. False if the draw
    /// must be dropped.
    /// shortcut: a root view has no size: the view, the refresh and the
    /// copy back cover all that is left of the title's buffer
    /// (`VICTORY_ROOT_UAV_MB` sets a limit for all three).
    fn root_uav(
        &mut self,
        list: &HostList,
        address: Option<u64>,
        param: u32,
        compute: bool,
        writes: bool,
    ) -> bool {
        const UNORDERED: i32 = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0;
        static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let limit = *LIMIT.get_or_init(|| {
            std::env::var("VICTORY_ROOT_UAV_MB")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .map_or(u64::MAX, |mb| mb << 20)
        });
        let find = |a: u64| {
            let s = crate::shadow::find(a, 1)?;
            // SAFETY: a live buffer.
            let flags = unsafe { s.buffer.GetDesc() }.Flags;
            if flags.0 & UNORDERED == 0 {
                once!("a root UAV of a buffer whose host copy shaders cannot write");
                return None;
            }
            Some(s)
        };
        #[cfg(feature = "diagnostics")]
        let pipeline = self.pipeline;
        let ready = |a: u64, s: &std::sync::Arc<crate::shadow::Shadow>| {
            let len = s.left(a).min(limit);
            #[cfg(feature = "diagnostics")]
            crate::bufmap::reading(crate::bufmap::Read::Root);
            s.refresh(list, a, len);
            if writes {
                #[cfg(feature = "diagnostics")]
                crate::host::wide_write(a, len, pipeline);
                s.gpu_writes(list, a, len);
            }
        };
        if !crate::pipeline::host::bounded_root_srvs() {
            let Some((a, s)) = address.and_then(|a| Some((a, find(a)?))) else {
                once!("a root UAV with nothing to bind: the draw is dropped");
                return false;
            };
            ready(a, &s);
            // From the 16 bytes below: the shader adds the rest.
            // SAFETY: a live buffer.
            let base = unsafe { s.buffer.GetGPUVirtualAddress() };
            let gpu = base + ((s.gpu(a) - base) & !15);
            if !self.send_view(compute, param, gpu) {
                return true;
            }
            // (The host copy's place stands for the title address, as for root views.)
            crate::list::oracle::name(list, gpu, a, "a root unordered-access view");
            // SAFETY: an open list; the address is in a live buffer.
            unsafe {
                if compute {
                    list.list.SetComputeRootUnorderedAccessView(param, gpu);
                } else {
                    list.list.SetGraphicsRootUnorderedAccessView(param, gpu);
                }
            }
            return true;
        }
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some((heap, host)) = heap.and_then(|h| Some((h, h.host()?))) else {
            once!("a root UAV without a bound view heap: the draw is dropped");
            return false;
        };
        let key = (std::ptr::from_ref(heap) as usize, address.unwrap_or(0));
        table_count(TableCount::RootAsked, 1);
        let (index, shadow) = match self.root_uav_slots.get(&key) {
            Some((index, shadow)) => (*index, address.zip(shadow.clone())),
            None => {
                table_count(TableCount::RootMade, 1);
                let shadow = address.and_then(|a| find(a).map(|s| (a, s)));
                let Some(index) = self.reserve_dynamic(heap, host, 1) else {
                    return false;
                };
                if let Some((a, s)) = &shadow {
                    // SAFETY: a live buffer.
                    let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                    let offset = s.gpu(*a) - base;
                    // Raw views start on 16 bytes: from the 16 bytes
                    // below, and the shader adds the rest to its offsets
                    // (`victory_shader::emit::USER_VIEW_BIAS`). (An address
                    // not on 16 bytes got a null view at first: the
                    // builder's counters are at such addresses.)
                    let bias = offset & 15;
                    host.raw_uav_at(index, &s.buffer, offset - bias, s.left(*a).min(limit) + bias);
                }
                if shadow.is_none() {
                    host.null_raw_uav_at(index);
                }
                self.root_uav_slots
                    .insert(key, (index, shadow.as_ref().map(|(_, s)| s.clone())));
                (index, shadow)
            }
        };
        if let Some((a, s)) = &shadow {
            ready(*a, s);
        }
        let handle = host.gpu_handle(index);
        if !self.send_view(compute, param, handle.ptr) {
            return true;
        }
        // (The list's own slot stands for the title address its view is made on.)
        crate::list::oracle::name(list, handle.ptr, crate::list::oracle::meaning_of(&("root unordered-access view", address)), "a root unordered-access view's slot");
        // SAFETY: an open list; the slot is in the bound view heap.
        unsafe {
            if compute {
                list.list.SetComputeRootDescriptorTable(param, handle);
            } else {
                list.list.SetGraphicsRootDescriptorTable(param, handle);
            }
        }
        true
    }

    /// Binds a root SRV as a one-view table
    /// ([`crate::pipeline::host::bounded_root_srvs`]): a raw view of the
    /// title buffer's host copy from `address` to the copy's end, or a null
    /// view (no address, no host copy, or an address not on 16 bytes). One
    /// dynamic slot per address per list, given back with the list's
    /// others. False if no slot could be had or no view heap is bound.
    fn root_srv_table(
        &mut self,
        list: &HostList,
        address: Option<u64>,
        param: u32,
        compute: bool,
        biased: bool,
    ) -> bool {
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some((heap, host)) = heap.and_then(|h| Some((h, h.host()?))) else {
            once!("a root SRV without a bound view heap: the draw is dropped");
            return false;
        };
        // A view that begins early is another view than one that does not
        // (title addresses stay below bit 63).
        let key = (
            std::ptr::from_ref(heap) as usize,
            address.unwrap_or(0) | u64::from(biased) << 63,
        );
        table_count(TableCount::RootAsked, 1);
        let (index, shadow) = match self.root_srv_slots.get(&key) {
            Some((index, shadow)) => (*index, address.zip(shadow.clone())),
            None => {
                table_count(TableCount::RootMade, 1);
                let shadow = address.and_then(|a| crate::shadow::find(a, 1).map(|s| (a, s)));
                let Some(index) = self.reserve_dynamic(heap, host, 1) else {
                    return false;
                };
                self.root_srv_slots
                    .insert(key, (index, shadow.as_ref().map(|(_, s)| s.clone())));
                match &shadow {
                    Some((a, s)) => {
                        // SAFETY: a live buffer.
                        let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                        let offset = s.gpu(*a) - base;
                        if biased {
                            // From the 16 bytes below; the shader adds the
                            // rest (`victory_shader::emit::USER_VIEW_BIAS`).
                            let bias = offset & 15;
                            host.raw_at(index, &s.buffer, offset - bias, s.left(*a) + bias);
                        } else if offset.is_multiple_of(16) {
                            host.raw_at(index, &s.buffer, offset, s.left(*a));
                        } else {
                            // Raw views start on 16 bytes; one from the
                            // aligned start would shift every read.
                            once!(
                                address = format_args!("{a:#x}"),
                                "a root SRV not on 16 bytes reads zeros"
                            );
                            host.null_raw_at(index);
                        }
                    }
                    None => host.null_raw_at(index),
                }
                (index, shadow)
            }
        };
        // As for root descriptors (`root_view`): all that is left of the
        // buffer is brought up to date. The first 1 MiB only left what lay
        // past it stale (most mesh vertex streams reach further).
        if let Some((a, s)) = &shadow {
            #[cfg(feature = "diagnostics")]
            crate::bufmap::reading(crate::bufmap::Read::Root);
            s.refresh(list, *a, s.left(*a));
        }
        let handle = host.gpu_handle(index);
        if !self.send_view(compute, param, handle.ptr) {
            return true;
        }
        // (The list's own slot stands for the title address its view is made on, and
        // whether it begins on the 16 bytes below.)
        crate::list::oracle::name(list, handle.ptr, crate::list::oracle::meaning_of(&("root shader-resource view", address, biased)), "a root shader-resource view's slot");
        // SAFETY: an open list; the slot is in the bound view heap.
        unsafe {
            if compute {
                list.list.SetComputeRootDescriptorTable(param, handle);
            } else {
                list.list.SetGraphicsRootDescriptorTable(param, handle);
            }
        }
        true
    }

    /// For a shader that picks buffers from the view heap by an index it
    /// computes (SM 6.6 dynamic resources): the GPU address of the heap's
    /// table of element strides, with every buffer view of the heap given
    /// its host slot and its memory brought up to date when `list` is
    /// submitted. Tables tell us which views a draw reads; nothing tells
    /// us which of the heap's a computed index names, so all of them are
    /// made ready, once per list.
    /// shortcut: the buffers are read, not written: what such a shader
    /// writes through a picked unordered access view stays in the host
    /// copy. A list refreshes them where it first runs such a shader;
    /// title writes recorded later in the same list are not seen.
    fn heap_buffers(&self, list: &HostList) -> Option<u64> {
        let heap = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())?;
        let host = heap.host()?;
        let gpu = host.strides_gpu()?;
        // One key per list, as textures have: no title resource is there.
        // (`VICTORY_SWEEP_PER_HEAP=1`, codec-d/cool_fox c64fc9b4: one per
        // heap's table of strides, whose GPU address is aligned; tagged so it
        // is not a title resource's.)
        const ONCE: usize = usize::MAX - 0x5e;
        let per_heap = sweep_per_heap();
        if !list.first_use(if per_heap { gpu as usize | 1 } else { ONCE }) {
            return Some(gpu);
        }
        // The list may outlive the title's heap object, which owns the table.
        if let Some(buffer) = host.strides_buffer() {
            list.keep(buffer);
        }
        // The pass itself once per frame: per list it ran up to 51 times a
        // frame over 81,000 views and 4,100 host copies, 18 s of every
        // frame (2026-11-24, run 11).
        // shortcut: what the title writes into such buffers between lists
        // of one frame is seen a frame late.
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        let frame = crate::frame::current();
        let last = if per_heap { &host.buffer_frame } else { &FRAME };
        if last.swap(frame, Ordering::Relaxed) == frame {
            return Some(gpu);
        }
        crate::bindsplit::lap(crate::bindsplit::Part::RootViews);
        let started = std::time::Instant::now();
        let mut stage = crate::timeline::span("the heap pass: begun, or done here");
        if crate::host::aside::on() {
            let at = std::ptr::from_ref(heap) as usize;
            list.refreshes_coming(move || {
                crate::descriptor::with_heap(at, |heap| {
                    // The list retains the original stride buffer. A newly
                    // allocated heap at the same CPU address has another one.
                    heap.host()
                        .filter(|h| !per_heap || h.strides_gpu() == Some(gpu))
                        .map(|h| heap_buffer_pass(heap, h, frame))
                })
                    .flatten()
                    .unwrap_or_default()
            });
        } else {
            for (shadow, from, to) in heap_buffer_pass(heap, host, frame) {
                #[cfg(feature = "diagnostics")]
                crate::bufmap::reading(crate::bufmap::Read::Heap);
                shadow.refresh(list, from, to - from);
            }
        }
        #[cfg(feature = "diagnostics")]
        let refreshed = std::time::Instant::now();
        stage.next("the heap pass: textures");
        self.heap_textures(list, heap, host);
        stage.end();
        #[cfg(feature = "diagnostics")]
        HEAP_SPLIT[2].fetch_add(refreshed.elapsed().as_nanos() as u64, Ordering::Relaxed);
        HEAP_BUFFER_PASSES.fetch_add(1, Ordering::Relaxed);
        HEAP_BUFFER_MICROS.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        crate::bindsplit::lap(crate::bindsplit::Part::HeapPass);
        Some(gpu)
    }

    /// Runs the pass that uploads textures picked by index
    /// ([`State::heap_textures`]) where nothing has asked for it yet
    /// ([`early_budgets`]): once a frame for a few milliseconds, at the
    /// frame's first draw with a view heap set, and with a larger budget
    /// of its own before every draw whose pixel shader is one of the
    /// title's bake programs. The uploads are recorded into `list` ahead
    /// of the draw being bound, as the world's pass records them.
    fn early_textures(&self, list: &HostList, p: &HostPipeline, compute: bool) {
        let (early_ms, bake_ms) = early_budgets();
        if compute || (early_ms == 0 && bake_ms == 0) {
            return;
        }
        let bake = bake_ms > 0
            && p.stages.iter().any(|s| BAKE_PIXEL_SHADERS.contains(&s.shader.hash.as_str()));
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        // The milliseconds this frame's bake draws have taken so far: a
        // frame has several, and together they get `bake_ms`.
        static BAKED_MS: AtomicU64 = AtomicU64::new(0);
        let frame = crate::frame::current();
        let first = FRAME.swap(frame, Ordering::Relaxed) != frame;
        if first {
            BAKED_MS.store(0, Ordering::Relaxed);
        }
        let left = bake_ms.saturating_sub(BAKED_MS.load(Ordering::Relaxed));
        let budget = if bake && left > 0 {
            // What a bake may read must be there now: up to 2 GiB.
            (left, 2 << 30)
        } else if first && early_ms > 0 {
            (early_ms, 64 << 20)
        } else {
            return;
        };
        let Some(heap) = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())
        else {
            return;
        };
        let Some(host) = heap.host() else {
            return;
        };
        let bake = bake && left > 0;
        if bake && !first && bake_exact() {
            let (writes, noted) = host.texture_news();
            if !noted && BAKE_SERVED.load(Ordering::Relaxed) == writes + 1 {
                return;
            }
        }
        let n = EARLY_TEXTURE_PASSES[usize::from(bake)].fetch_add(1, Ordering::Relaxed) + 1;
        if bake && n.is_power_of_two() {
            let [slots, due, ..] = HEAP_TEXTURES_QUEUE.each_ref().map(|c| c.load(Ordering::Relaxed));
            tracing::info!(
                frame,
                bakes = n,
                queued_at_the_last_pass = slots,
                due_at_the_last_pass = due,
                uploaded_so_far = HEAP_TEXTURES.load(Ordering::Relaxed),
                "a draw of the title's decoration bake: textures picked by index are uploaded first (VICTORY_BAKE_TEXTURES_MS=0: not)"
            );
        }
        let began = std::time::Instant::now();
        PASS_BUDGET.set(Some((budget.0, budget.1, bake)));
        crate::texture::BAKING.set(bake && bake_exact());
        self.heap_textures(list, heap, host);
        crate::texture::BAKING.set(false);
        PASS_BUDGET.set(None);
        if bake {
            BAKED_MS.fetch_add(began.elapsed().as_millis() as u64, Ordering::Relaxed);
        }
    }

    /// The queue's side of the card accounting line
    /// (`crate::resource::card_accounting`, which says what the line
    /// holds): the slots that are due, by what their texture has on the
    /// card. Off unless `VICTORY_CARD_ACCOUNTING=1`; then at the first pass
    /// that finds the card without room, and every five seconds after it.
    /// Nothing is made, uploaded or counted as used here. For 18,000 due
    /// slots: 18,000 looks at a title slot and at the texture it views, a
    /// lock each, some milliseconds of the thread that records the frame.
    fn card_accounting(
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        frame: u64,
        room: bool,
    ) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("VICTORY_CARD_ACCOUNTING").is_some_and(|v| v == "1")) {
            return;
        }
        // When the next line is due (0: none yet, the card has had room).
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let now = crate::host::now_ms().max(1);
        let next = NEXT.load(Ordering::Relaxed);
        // (With levels on demand the card may never be without room: the
        // lines then start with the first texture made that way.)
        let by_level = crate::tiles::STATS[4].load(Ordering::Relaxed) > 0;
        let due_now = if next == 0 { !room || by_level } else { now >= next };
        if !due_now || NEXT.compare_exchange(next, now + 5000, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return;
        }
        // Due slots; of them uploaded before; of them viewing nothing the
        // title fills; and the textures (each once) whose host copy is
        // alive, with their bytes on the card.
        let mut due = [0u64; 5];
        // Textures (each once) that never had a host copy, and ones whose
        // host copy was let go: where their memory is, and its bytes.
        let (mut never, mut gone) = (Vec::new(), Vec::new());
        let mut seen = std::collections::BTreeSet::new();
        for (index, uploaded) in host.texture_slots_all_due(frame) {
            due[0] += 1;
            due[1] += u64::from(uploaded);
            let state = match heap.handle(index).and_then(crate::descriptor::view) {
                Some(View::Placed(false, resource, desc)) if resource[0] != 1 => {
                    let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
                    match crate::resource::placed_known(address, &resource) {
                        Some(texture) => crate::resource::copy_state(texture),
                        // No title texture was made for it: the pass never
                        // got as far as making one.
                        None => Some((0, crate::resource::placed_bytes(&resource).unwrap_or(0), address)),
                    }
                }
                Some(View::Shader(object, _)) if crate::resource::title_fills(object as This) => {
                    crate::resource::copy_state(object as This)
                }
                _ => None,
            };
            let Some((state, bytes, memory)) = state else {
                due[2] += 1;
                continue;
            };
            if !seen.insert(memory) {
                continue;
            }
            match state {
                2 => {
                    due[3] += 1;
                    due[4] += bytes;
                }
                1 => gone.push((memory, bytes)),
                _ => never.push((memory, bytes)),
            }
        }
        crate::resource::card_accounting(room, due, never, gone);
    }

    /// The texture side of [`State::heap_buffers`]: textures the title fills
    /// itself (streamed pages, layout-library copies) whose views sit in the
    /// view heap are created (placed textures have no host texture until
    /// something reads them) and uploaded, as a table read would do, for
    /// shaders that pick them by a computed index. Within a budget of bytes
    /// per frame and in all; the rest waits for later lists and frames.
    /// The most recently written slots first (`TextureQueue::due`); slots
    /// draws read through tables are not in the queue.
    /// shortcut: uploaded once, and again only when the title rewrites the
    /// slot. A placed texture not all mapped yet is uploaded with what is
    /// there and looked at again (1, 2, 4, ... frames later, at most about
    /// a second): uploaded again when more of it is mapped. Pages mapped
    /// in place of others, and contents changed with no descriptor write,
    /// are missed (hook the page-mapping events for those).
    /// `VICTORY_HEAP_TEXTURES=0` turns it off.
    fn heap_textures(
        &self,
        list: &HostList,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
    ) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_TEXTURES").is_none_or(|v| v != "0")) {
            return;
        }
        let memory = crate::host::host().and_then(|h| h.video_memory());
        // `VICTORY_TEXTURE_STAGE_MB` sets it: a backlog of tens of thousands of
        // textures (a scene's first minutes) then drains in fewer frames.
        static PER_FRAME_MB: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        let asked = *PER_FRAME_MB.get_or_init(|| {
            std::env::var("VICTORY_TEXTURE_STAGE_MB").ok().and_then(|v| v.trim().parse::<u64>().ok())
        });
        let per_frame = match asked {
            Some(mb) => mb << 20,
            None => {
                let base = staging_budget_per_frame(memory.map(|[budget, ..]| budget));
                // (`VICTORY_RESIDENCY=1` with 32 GiB of RAM or less: 128 MiB.)
                if crate::residency::limited_host_ram() { base.min(128 << 20) } else { base }
            }
        };
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        static SPENT: AtomicU64 = AtomicU64::new(0);
        let frame = crate::frame::current();
        if FRAME.swap(frame, Ordering::Relaxed) != frame {
            SPENT.store(0, Ordering::Relaxed);
        }
        // No more of them are made while the card has no room
        // (`resource::room`): by what is alive now, not by what was ever
        // staged (4 GB in all, after which later textures stayed empty for
        // the run). The ones nothing names any more are let go, which
        // makes room again: so the slots are still looked at (the pass
        // returned here, and a slot whose texture had been streamed out
        // kept its host copy for as long as the card was full).
        let mut room = crate::resource::room(memory);
        // Bytes uploaded by this pass since the card was last asked
        // whether it has room: asked again every 32 MiB (a pass may upload
        // 192 MB and more, and one asking a pass let the queue run some
        // 400 MB past its line while the world loaded: run 193).
        let mut since_asked = 0u64;
        if !room {
            HEAP_TEXTURES_FULL.fetch_add(1, Ordering::Relaxed);
            once!("textures picked by index: the card has no room for more; they wait");
        }
        let mut refused = 0;
        // Room again: the slots held back while the card was full are due
        // now (`full_card_pass`).
        if room {
            host.texture_slots_room(frame);
        }
        // Slots whose texture's memory the runtime mapped, unmapped or
        // wrote since the last pass are due again.
        host.texture_slots_remapped(frame);
        host.texture_slots_short(frame);
        // The slots of textures whose first level with memory (levels on
        // demand), or whose host copy for one with more levels, changed since
        // the last pass are made again from it; those whose new view's upload
        // has run are made from that.
        host.texture_views_remade();
        host.texture_slots_flip();
        // And with room, the textures whose upload left a held level
        // without the card's memory are uploaded again.
        if room {
            host.texture_slots_waiting(frame);
        }
        let baking = crate::texture::BAKING.get();
        let (mut due, census) = host.texture_slots_due(frame, if baking { 1 << 16 } else { 4096 });
        // (Those that are due later after all that are due.)
        let on_time = due.len();
        if baking {
            let known: std::collections::HashSet<u32> = due.iter().map(|&(index, _)| index).collect();
            static AHEAD: AtomicU64 = AtomicU64::new(u64::MAX);
            let again = AHEAD.swap(frame, Ordering::Relaxed) == frame;
            let (ahead, _) = host.texture_slots_due(frame + BAKE_AHEAD[usize::from(again)], 1 << 16);
            due.extend(ahead.into_iter().filter(|(index, _)| !known.contains(index)));
        }
        HEAP_TEXTURES_WAITING.store(census[0], Ordering::Relaxed);
        for (count, now) in HEAP_TEXTURES_QUEUE.iter().zip(census) {
            count.store(now, Ordering::Relaxed);
        }
        // Why they wait, a line a second (`VICTORY_TEXWAIT=1`).
        let texwait = crate::texwait::on();
        if texwait {
            crate::texwait::count(crate::texwait::PASSES, 1);
            if crate::texwait::due(crate::host::now_ms()) {
                crate::texwait::line(&host.texture_reasons(frame), &crate::descriptor::host::flips_waiting());
            }
        }
        // Where the card's memory is, and what the due slots would need
        // (`VICTORY_CARD_ACCOUNTING=1`; a line when the card first has no
        // room, and every five seconds after it).
        Self::card_accounting(heap, host, frame, room);
        // The frames in about four seconds, between 16 and 256: how long a
        // slot with nothing to upload waits at most for its next look. In
        // frames alone it was 120: four minutes at the opening cutscene's
        // half a frame per second, while the title streams by the clock.
        // (About a second before the runtime told of the memory it maps:
        // the looks are now only for what that does not tell.)
        static PASSED: AtomicU64 = AtomicU64::new(0);
        let now = crate::host::now_ms();
        let took = now.saturating_sub(PASSED.swap(now, Ordering::Relaxed)).max(1);
        // (`took` is since the last pass, of any heap and list: several a
        // frame, so this was often 256 frames, 13-18 s at 14-20 frames a
        // second; `VICTORY_TEXTURE_LOOK_MS` counts by the frame's time.)
        let most = match look_ms() {
            Some(ms) => (ms / frame_ms(frame, now)).clamp(1, 256),
            None => (4000 / took).clamp(16, 256),
        };
        // What a table entry of a texture a shader samples says.
        let sampled = UsedResource {
            kind: ResourceType::Srv,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 8,
            user_data: 0,
            slot: 0,
        };
        // Also within a time per pass: the pass runs on a thread that
        // records the frame, and making and staging 192 MB of textures took
        // 1.6-2.2 s of each of the world's first twenty frames (run 20).
        // The rest waits for the next frames, as it does past the bytes.
        static SPAN_MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let span = std::time::Duration::from_millis(*SPAN_MS.get_or_init(|| {
            std::env::var("VICTORY_TEXTURE_STAGE_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(250)
        }));
        // A backlog (a scene's first minutes: 22,000 slots due, 2-3 minutes of black
        // surfaces at 192 MB a frame) gets three times the bytes and the time until it
        // drains; `VICTORY_TEXTURE_CATCHUP=0` keeps the plain budget.
        static CATCHUP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let catchup = *CATCHUP.get_or_init(|| std::env::var_os("VICTORY_TEXTURE_CATCHUP").is_none_or(|v| v != "0"));
        let (per_frame, span) = if catchup && on_time >= 1024 { (per_frame * 3, span * 3) } else { (per_frame, span) };
        // A run made early (`State::early_textures`) has a budget of its
        // own: its bytes on top of what the frame has spent so far.
        // (Not `most`: that is the longest wait between looks, used below.)
        let (span, bytes_at_most) = match PASS_BUDGET.get() {
            Some((ms, bytes, _)) => {
                (std::time::Duration::from_millis(ms), SPENT.load(Ordering::Relaxed).saturating_add(bytes))
            }
            None => (span, per_frame),
        };
        // (`VICTORY_RESIDENCY=1`, codec-d/cool_fox: the frame's ceiling while
        // the system is short of memory, after the catch-up and early budgets;
        // not for a bake, which samples its textures at once.)
        let required = PASS_BUDGET.get().is_some_and(|(_, _, bake)| bake);
        let bytes_at_most = if required || asked.is_some() {
            bytes_at_most
        } else {
            crate::residency::prefetch_limit(
                bytes_at_most,
                crate::residency::pressured(),
                crate::residency::critical_commit(),
                crate::residency::limited_host_ram(),
                crate::texture::live_staging_bytes(),
            )
        };
        let began = std::time::Instant::now();
        BAKE_SERVED.store(0, Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        tex_census(0, 1);
        let mut served = true;
        for (index, write) in due {
            if SPENT.load(Ordering::Relaxed) >= bytes_at_most || began.elapsed() > span {
                if texwait {
                    let at = if SPENT.load(Ordering::Relaxed) >= bytes_at_most {
                        crate::texwait::STOP_BYTES
                    } else {
                        crate::texwait::STOP_TIME
                    };
                    crate::texwait::count(at, 1);
                }
                served = false;
                break;
            }
            // A placed texture whose memory is not mapped (not streamed in
            // yet, or streamed out again: the heap keeps tens of thousands
            // of such views) gets no host texture; looked at again soon (a
            // title writes a texture's view before its pages are mapped,
            // and the pass runs early in a frame). One of which some is
            // mapped (a texture streaming in: its smaller mips lie at the
            // start of its memory and arrive first) is uploaded with what
            // is there, and again when more is. (It was uploaded again
            // every 120 frames, changed or not; and asked by its first
            // page alone, one whose first page is the one missing counted
            // as not there.)
            // A slot uploaded whole is looked at again a few times
            // (`RECHECK_FRAMES`): the title writes a texture's view, and
            // may fill the texture's memory itself only afterwards, with
            // no descriptor write and nothing from the runtime to tell of
            // it. The host copy then kept what the memory held at the
            // first look for the rest of the run. The look reads 48 KiB;
            // only a changed texture is uploaded again.
            // `VICTORY_HEAP_RECHECK=0`: uploaded once, as before.
            // One found changed by such a look is looked at in the next frame
            // again: the textures left that change unnoticed are ones the
            // title paints all the time through another view of their pages
            // (all their blocks are shown at other addresses too), and each
            // was shown four frames late, over and over.
            let mut again_in = RECHECK_FRAMES[0];
            #[cfg(feature = "diagnostics")]
            tex_census(1, 1);
            if let Some((at, len, print, looks, uploaded)) = host.texture_slot_checked(index) {
                #[cfg(feature = "diagnostics")]
                let looked = std::time::Instant::now();
                let as_it_was = crate::texture::fingerprint(at, len) == print;
                #[cfg(feature = "diagnostics")]
                {
                    tex_census(4, looked.elapsed().as_nanos() as u64);
                    tex_census(if as_it_was { 2 } else { 3 }, 1);
                }
                crate::texwait::lean_count(crate::texwait::LEAN_LOOKED);
                // (This look is the slot's `looks + 1`-th.) Whether its memory
                // is the title's at no other address: asked only where the
                // lean form decides or counts (`crate::texwait::recheck_lean`).
                let done = looks.saturating_add(1);
                let own = || crate::inplace::other_views(at as usize & !0xffff, (at + len) as usize, 1).is_empty();
                if as_it_was {
                    HEAP_TEXTURES_RECHECKED[0].fetch_add(1, Ordering::Relaxed);
                    let lean = crate::texwait::recheck_lean();
                    let ends = lean
                        && done >= crate::texwait::LEAN_LOOKS
                        && crate::texwait::lean_ends(lean, index, done, own(), crate::texwait::lean_sample());
                    match RECHECK_FRAMES.get(usize::from(looks) + 1).filter(|_| !ends) {
                        Some(wait) => {
                            host.texture_slot_recheck(index, write, frame + wait, (at, len), print, looks + 1, uploaded)
                        }
                        None => {
                            if ends {
                                crate::texwait::lean_count(crate::texwait::LEAN_ENDED);
                            }
                            host.texture_slot_done(index, write, None)
                        }
                    }
                    continue;
                }
                crate::texwait::lean_count(crate::texwait::LEAN_CHANGED);
                // `check`: whether anything announced it (`crate::owntex`).
                crate::owntex::look_changed(at, len);
                if crate::texwait::lean_would_miss(done, true) && own() {
                    let on = crate::texwait::recheck_lean();
                    crate::texwait::lean_count(if on { crate::texwait::LEAN_MISSED_ON } else { crate::texwait::LEAN_MISSED_OFF });
                    static MISSES: AtomicU64 = AtomicU64::new(0);
                    if MISSES.fetch_add(1, Ordering::Relaxed) < 100 {
                        tracing::warn!(
                            slot = index,
                            address = format_args!("{at:#x}"),
                            bytes = len,
                            look = done,
                            frames_after_upload = frame.saturating_sub(uploaded),
                            lean = on,
                            "a texture on memory of its own changed after the lean form's last look (VICTORY_RECHECK_LEAN would miss it)"
                        );
                    }
                }
                if recheck_soon() {
                    again_in = 1;
                }
                let n = HEAP_TEXTURES_RECHECKED[1].fetch_add(1, Ordering::Relaxed);
                if n < 200 || n.is_multiple_of(1000) {
                    // Whether its pages are the title's at other addresses
                    // too: what is written there is told of there alone.
                    let elsewhere = crate::inplace::shown_elsewhere(at as usize & !0xffff, (at + len) as usize);
                    let first = heap.handle(index).and_then(crate::descriptor::view).map_or(0, |view| match view {
                        View::Placed(false, _, desc) => crate::resource::first_mip(&desc),
                        _ => 0,
                    });
                    tracing::warn!(
                        first_level = first,
                        blocks_shown_elsewhere = elsewhere.len(),
                        slot = index,
                        address = format_args!("{at:#x}"),
                        bytes = len,
                        frames_after_upload = frame.saturating_sub(uploaded),
                        looks,
                        changed = n + 1,
                        "a texture picked by index changed after its upload with nothing to tell of it: uploaded again"
                    );
                }
            }
            let mut partly = None;
            let mut there = None;
            if let Some(View::Placed(false, resource, desc)) = heap.handle(index).and_then(crate::descriptor::view) {
                let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
                let first = crate::resource::first_mip(&desc);
                let len = crate::resource::placed_bytes_from(&resource, first).unwrap_or(1);
                let mapped = crate::texture::mapped_bytes(address as *const u8, len as usize);
                if mapped == 0 {
                    HEAP_TEXTURES_AWAY.fetch_add(1, Ordering::Relaxed);
                    // Streamed out: what the slot showed is let go.
                    host.texture_slot_gone(index);
                    host.texture_slot_later(index, write, frame, most);
                    continue;
                }
                host.texture_slot_here(index);
                there = Some(mapped);
                if mapped < len {
                    if mapped <= host.texture_slot_mapped(index) {
                        HEAP_TEXTURES_PARTLY[0].fetch_add(1, Ordering::Relaxed);
                        host.texture_slot_later(index, write, frame, most);
                        continue;
                    }
                    if !crate::texture::committed(address as *const u8, 1) {
                        HEAP_TEXTURES_PARTLY[2].fetch_add(1, Ordering::Relaxed);
                    }
                    partly = Some(mapped);
                }
            }
            // A texture object the host renders to or writes holds the
            // host's own contents: nothing to bring up to date, and this
            // pass is no use of it (its host copy is made when something
            // uses it, and its slots then: `descriptor::make_waiting`).
            if let Some(View::Shader(object, _)) = heap.handle(index).and_then(crate::descriptor::view)
                && crate::resource::buffer_bytes(object as This).is_none()
                && !crate::resource::title_fills(object as This)
            {
                host.texture_slot_done(index, write, None);
                continue;
            }
            // From here on a host texture is made: not without room. The
            // slot stays due.
            // Not so a slot already made from this very view: its host
            // texture exists, and uploading it again takes none of the
            // card's memory. It was refused all the same, so a texture the
            // title filled after its first upload kept its empty host copy
            // from the moment the card reached the line, which is the first
            // world frame in eight launches of nine: the same slots were
            // found changed again at every pass and never uploaded (run
            // 179: 33,000 such findings), and the main character's face
            // had its colour only in the launches that entered the world
            // under the line. `VICTORY_REUPLOAD_WHEN_FULL=0`: refused, as
            // before.
            if !room {
                let has_its_texture = reupload_when_full()
                    && heap.handle(index).is_some_and(|handle| host.texture_slot_made_from(index, handle));
                if !has_its_texture {
                    refused += 1;
                    if texwait {
                        crate::texwait::count(crate::texwait::REFUSED_ROOM, 1);
                    }
                    if full_card_pass() {
                        // Held back for the frames of about four seconds
                        // (`most`), or until the card has room; the pass
                        // goes on, within a count that bounds one pass.
                        host.texture_slot_held(index, write, frame + most);
                        if refused > 1024 {
                            break;
                        }
                    } else if refused > 256 {
                        break;
                    }
                    continue;
                }
                let n = HEAP_TEXTURES_REUPLOADED_FULL.fetch_add(1, Ordering::Relaxed) + 1;
                if n == 1 || n.is_multiple_of(500) {
                    tracing::info!(
                        so_far = n,
                        slot = index,
                        "a texture already on the card is brought up to date although the card has no room for new ones"
                    );
                }
            }
            // (`VICTORY_RESIDENCY=1`: no new host texture or staging while
            // commit is short; after the unmapped slots above were let go.)
            if !crate::residency::admit_texture_pass(required) {
                if texwait {
                    crate::texwait::count(crate::texwait::STOP_GUARD, 1);
                }
                served = false;
                break;
            }
            // A slot that shows the texture by an earlier view of it (one
            // from another level) goes on doing so until the upload of what
            // the new one shows has run.
            let shows_other = !baking
                && crate::resource::held_only()
                && heap.handle(index).is_some_and(|handle| host.texture_slot_shows_other(index, handle));
            // A slot that shows nothing of it yet, or something else, shows it
            // when the upload has run too.
            let late = !shows_other
                && !baking
                && crate::descriptor::host::show_after()
                && heap.handle(index).is_some_and(|handle| !host.texture_slot_made_from(index, handle));
            let view = heap.handle(index).and_then(|handle| {
                if shows_other || late { crate::descriptor::view(handle) } else { host.mirror(index, handle, true) }
            });
            let at_once = || {
                if late && let Some(handle) = heap.handle(index) {
                    let _ = host.mirror(index, handle, true);
                }
            };
            let placed = view.as_ref().and_then(crate::descriptor::host::placed_texture);
            let resource = match placed.as_ref().or(view.as_ref()) {
                Some(&View::Shader(resource, _)) => resource as This,
                _ => {
                    at_once();
                    host.texture_slot_done(index, write, None);
                    continue;
                }
            };
            let texture = crate::resource::host_resource(resource);
            let title_fills = texture.is_some_and(crate::texture::title_written);
            if !title_fills {
                at_once();
                // a render target, a depth or unordered access texture: the host's own
                host.texture_slot_done(index, write, None);
                continue;
            }
            // A texture that has a staging buffer now is one draws read
            // through a table: they upload it, and check it at every
            // submission that samples it.
            let tabled = crate::texture::is_staged(resource);
            // The host copy holds these very bytes: nothing to upload.
            let first = match (&placed, &view) {
                (Some(_), Some(View::Placed(_, _, desc))) => crate::resource::first_mip(desc),
                _ => 0,
            };
            #[cfg(feature = "diagnostics")]
            let checked = std::time::Instant::now();
            let same = !tabled && crate::texture::unchanged(resource, first);
            #[cfg(feature = "diagnostics")]
            if !tabled {
                tex_census(7, checked.elapsed().as_nanos() as u64);
                tex_census(if same { 5 } else { 6 }, 1);
            }
            if same {
                HEAP_TEXTURES_SAME.fetch_add(1, Ordering::Relaxed);
                if shows_other && let Some(handle) = heap.handle(index) {
                    let _ = host.mirror(index, handle, true);
                }
                // Its bytes are in, or on the way there in a list before.
                if late && texture.is_some_and(crate::pool::fresh) && !crate::texture::ahead::there(resource) {
                    if let Some(handle) = heap.handle(index) {
                        host.texture_slot_show_after(list, index, handle);
                    }
                } else {
                    at_once();
                }
                let again = partly.map(|mapped| (frame + 1, mapped));
                // (Not for a texture whose memory's writes are announced:
                // `crate::owntex`.)
                let memory = if again.is_none() && heap_recheck() { crate::texture::title_span(resource, first) } else { None }
                    .filter(|&(at, len)| crate::owntex::looks_after_upload(at, len));
                match memory {
                    Some((at, len)) => {
                        #[cfg(feature = "diagnostics")]
                        let printed = std::time::Instant::now();
                        let print = crate::texture::fingerprint(at, len);
                        crate::owntex::printed(at, len);
                        #[cfg(feature = "diagnostics")]
                        {
                            tex_census(8, 1);
                            tex_census(9, printed.elapsed().as_nanos() as u64);
                        }
                        host.texture_slot_recheck(index, write, frame + again_in, (at, len), print, 0, frame);
                    }
                    None => host.texture_slot_done(index, write, again),
                }
                continue;
            }
            // The first upload of a texture no list has used: on a queue of
            // its own, and the slot shows it as soon as that has run.
            let ahead = if late && !tabled && texture.is_some_and(crate::pool::fresh) {
                crate::texture::ahead::take(resource, first, there.filter(|_| partly.is_none()).unwrap_or(u64::MAX))
            } else {
                None
            };
            if let Some(ahead) = &ahead {
                use crate::texture::ahead::Taken;
                let (Taken::New(job) | Taken::Known(job)) = ahead;
                if let Some(handle) = heap.handle(index) {
                    host.texture_slot_show_ahead(job, index, handle);
                }
                if let Taken::New(job) = ahead {
                    crate::texture::ahead::send(job);
                }
            }
            let late = late && ahead.is_none();
            if let Some(view) = &view
                && ahead.is_none()
            {
                // (What was found mapped of it a moment ago is not asked
                // again, unless the host copy may need more.)
                crate::texture::PICKING.set(Some(there.filter(|_| partly.is_none()).unwrap_or(u64::MAX)));
                let _ = crate::residency::take_staging_deferred();
                #[cfg(feature = "diagnostics")]
                let uploading = std::time::Instant::now();
                readable(list, sampled.kind, view);
                #[cfg(feature = "diagnostics")]
                {
                    tex_census(10, 1);
                    tex_census(11, uploading.elapsed().as_nanos() as u64);
                }
                crate::texture::PICKING.set(None);
            }
            // A staging buffer refused or put off (`crate::residency`) leaves
            // the slot due: marking it served would lose its only retry.
            if ahead.is_none()
                && (crate::residency::take_staging_deferred() || crate::residency::upload_refused())
            {
                if texwait {
                    crate::texwait::count(crate::texwait::STOP_GUARD, 1);
                }
                served = false;
                break;
            }
            if let Some((since, waited, away)) = host.texture_slot_since(index) {
                use crate::texlate::{Kind, note};
                note(if waited { Kind::Waited } else { Kind::Ready }, since);
                note(Kind::Noticed, away);
                // Of a slot that waited for its memory: whether the runtime's
                // word of the mapping made it due, or a timed look found it.
                if texwait && waited && partly.is_none() {
                    let looked = host.texture_slot_looks(index) > 0;
                    crate::texwait::count(if looked { crate::texwait::UP_LOOKED } else { crate::texwait::UP_TOLD }, 1);
                }
            }
            if shows_other && let Some(handle) = heap.handle(index) {
                host.texture_slot_flip(list, index, handle);
            }
            if late && let Some(handle) = heap.handle(index) {
                host.texture_slot_show_after(list, index, handle);
            }
            #[cfg(feature = "diagnostics")]
            if crate::book::on()
                && let Some(texture) = texture.filter(|t| crate::pool::fresh(t))
            {
                use windows::core::Interface;
                let raw = texture.as_raw() as usize;
                let asked = crate::host::submissions();
                list.defer_host(move || {
                    let (started, finished) = crate::host::submissions();
                    crate::book::note(raw, || {
                        format!(
                            "; upload for slot {index} recorded at submissions {asked:?}, sent as submission {started} (finished {finished}) at {:.3} s",
                            crate::host::now_ms() as f64 / 1e3
                        )
                    });
                });
            }
            // A texture view the host refuses removes the device: name it.
            static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !GONE.load(Ordering::Relaxed)
                && let Some(why) = crate::descriptor::host::device_removed()
            {
                GONE.store(true, Ordering::Relaxed);
                let text: String = format!("{view:?}").chars().take(300).collect();
                tracing::error!(why, slot = index, "the host device went while textures picked by index were made ready; last: {text}");
                crate::host::log_removal_context();
                return;
            }
            let (bytes, whole) = crate::texture::staged(resource, there.is_none()).unwrap_or((0, true));
            // Not all of it there: looked at again next frame, and from
            // then on as a slot with nothing new (a placed texture: until
            // more of it is mapped; a texture object at an address the
            // title mapped: again in 120 frames, as before).
            let again = match partly {
                Some(mapped) => Some((frame + 1, mapped)),
                None => (!whole).then_some((frame + 120, 0)),
            };
            if again.is_some() {
                HEAP_TEXTURES_PARTLY[1].fetch_add(1, Ordering::Relaxed);
            }
            if tabled {
                // Nothing was staged here, so nothing is counted or spent,
                // and the staging buffer stays: taking it away made the
                // next draw that reads the texture through a table stage,
                // detile and upload all of it once more.
                HEAP_TEXTURES_TABLED.fetch_add(1, Ordering::Relaxed);
                host.texture_slot_done(index, write, again);
                continue;
            }
            // Uploaded: the list holds the staging buffer until it has run;
            // a table read, or the next look at a texture not all mapped
            // yet, makes it anew. (Kept for those until now: every partly
            // streamed texture of the heap held a staging buffer of its full
            // size for good.)
            let memory = if again.is_none() && heap_recheck() {
                crate::texture::staged_memory(resource)
            } else {
                None
            }
            .filter(|&(at, len)| crate::owntex::looks_after_upload(at, len));
            crate::texture::unstage(resource);
            SPENT.fetch_add(bytes, Ordering::Relaxed);
            since_asked += bytes;
            if room && since_asked >= 32 << 20 {
                since_asked = 0;
                room = crate::resource::room(crate::host::host().and_then(|h| h.video_memory()));
            }
            HEAP_TEXTURE_BYTES.fetch_add(bytes, Ordering::Relaxed);
            HEAP_TEXTURES.fetch_add(1, Ordering::Relaxed);
            if texwait {
                crate::texwait::count(if again.is_some() { crate::texwait::UP_PARTLY } else { crate::texwait::UP_WHOLE }, 1);
                crate::texwait::count(crate::texwait::UP_BYTES, bytes);
            }
            match memory {
                // Whole and uploaded: looked at again (see above).
                Some((at, len)) => {
                    let print = crate::texture::fingerprint(at, len);
                    crate::owntex::printed(at, len);
                    host.texture_slot_recheck(index, write, frame + again_in, (at, len), print, 0, frame);
                }
                None => host.texture_slot_done(index, write, again),
            }
        }
        if baking && served {
            BAKE_SERVED.store(host.texture_news().0 + 1, Ordering::Relaxed);
        }
    }

    /// For the frame listing, after a dropped dispatch's line: its group
    /// counts and the compute root arguments it was recorded with (root
    /// constants as hex dwords, root views with the title buffer they
    /// point into). A program that does not translate has no bindings to
    /// list; these say which memory it would have read and written (the
    /// ray-tracing structure builder passes its buffers this way).
    #[cfg(feature = "diagnostics")]
    fn list_dropped_roots(&self, groups: [u32; 3]) {
        crate::capture::op(0, || {
            use std::fmt::Write;
            let [x, y, z] = groups;
            let mut text = format!("  its roots ({x}x{y}x{z}):");
            for (slot, root) in self.compute.iter().enumerate() {
                match root {
                    Root::None => {}
                    Root::Table(a) => {
                        let _ = write!(text, " {slot}=table {a:#x}");
                    }
                    Root::Constants(v) => {
                        let _ = write!(text, " {slot}=constants {:x?}", &v[..v.len().min(48)]);
                    }
                    Root::View(a) => {
                        let _ = write!(text, " {slot}=view {a:#x}");
                        match crate::shadow::extent(*a) {
                            Some((start, len)) => {
                                let _ = write!(text, " in buffer {start:#x}+{len:#x}");
                            }
                            None => text.push_str(" in no buffer"),
                        }
                    }
                }
            }
            text
        });
    }

    /// Runs a dispatch on the host.
    pub(crate) fn dispatch(&mut self, list: &HostList, x: u32, y: u32, z: u32, flags: u32) {
        // It may write the arguments a window holds clamped.
        self.window = None;
        #[cfg(feature = "diagnostics")]
        if crate::pipeline::is_skipped(self.pipeline as This) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            crate::pipeline::note_drop(self.pipeline as This);
            return;
        }
        // The ray-tracing structure builder's stages run all or none.
        if crate::pipeline::is_builder(self.pipeline as This) && !crate::pipeline::builder_runs() {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            {
                crate::pipeline::note_why("a stage of the ray-tracing structure builder, which is off".to_owned());
                self.list_dropped_roots([x, y, z]);
            }
            return;
        }
        let Some(p) = self.host() else {
            once!(
                pipeline = format_args!("{:#x}", self.pipeline),
                "a dispatch without a host pipeline dropped"
            );
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            {
                crate::pipeline::note_drop(self.pipeline as This);
                self.list_dropped_roots([x, y, z]);
            }
            return;
        };
        if !p.compute {
            once!("a dispatch with a graphics pipeline");
            return;
        }
        if !self.bind(list, p, true) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            // A stage of the structure builder that cannot be bound is a
            // dropped stage: the others stop too.
            if crate::pipeline::is_builder(self.pipeline as This) {
                crate::pipeline::builder_rests("one of its dispatches could not be bound");
            }
            return;
        }
        #[cfg(feature = "diagnostics")]
        list.note_op(|| self.op_text(format!("dispatch {x}x{y}x{z}"), true));
        #[cfg(feature = "diagnostics")]
        if crate::pipeline::is_builder(self.pipeline as This) {
            crate::capture::op(list as *const _ as usize, || format!("builder {}", p.name));
            self.list_dropped_roots([x, y, z]);
        }
        // Counted in threads: whole groups of them, and the program is told
        // how many of the last one run, where it asks (its `bind` set that to
        // all of them).
        let size = (flags & THREAD_DIMENSIONS != 0 && thread_dimensions())
            .then(|| p.stages.first().and_then(|s| s.translated().threads))
            .flatten();
        let threads = [x, y, z];
        let [x, y, z] = size.map_or(threads, |size| dispatch_groups(threads, size));
        if size.is_some() {
            if !crate::pipeline::is_builder(self.pipeline as This) {
                once!(pipeline = p.name, "a dispatch counted in threads that is not the structure builder's");
            }
            if let Some((param, word)) = compute_word(p, victory_shader::emit::USER_DISPATCH_THREADS_X) {
                // SAFETY: an open list; the root signature has the word.
                unsafe { list.list.SetComputeRoot32BitConstant(param, threads[0], word) };
                // (Not what `bind` sent: the next one sends its words again.)
                self.sent[1].forget(param);
            }
        }
        // SAFETY: an open list with everything set.
        unsafe { list.list.Dispatch(x, y, z) };
        self.buffers_written();
        DISPATCHED.fetch_add(1, Ordering::Relaxed);
        if let Some(role) = p.stages.first().and_then(|s| s.shader.ambient)
            && crate::ambient::on()
            // (Not in the stream of a list recorded both ways: it would take
            // the frame's keeping a second time; on the host side it is our
            // own work for the oracle.)
            && !crate::list::thin::in_shadow()
            && {
                let _own = crate::list::oracle::own(list, "the stand-in for the indirect light", 0);
                self.ambient(list, p, role)
            }
        {
            self.host_pipeline = 0;
            self.host_roots[1] = 0;
        }
        if p.stages.first().is_some_and(|s| s.shader.probe.is_some()) {
            self.light_probe(list, p, true);
        }
    }

    /// The stand-in for the indirect light after a dispatch of `p`
    /// (`crate::ambient`). Whether it recorded anything.
    fn ambient(&self, list: &HostList, p: &HostPipeline, role: crate::ambient::Role) -> bool {
        use crate::ambient::{AIR, DEPTH, LIGHT, RADIANCE, Role, Views};
        let Some(t) = p.stages.first().map(|s| s.translated()) else {
            return false;
        };
        let entry = |kind: ResourceType, at: (u8, u32)| self.table_view(t, true, kind, at);
        let at = match role {
            Role::Resolve => LIGHT,
            Role::Radiance => RADIANCE,
            Role::Air => AIR,
        };
        let Some((of, image)) = entry(ResourceType::Uav, at) else {
            once!(?role, "no stand-in for the indirect light: no image to write");
            return false;
        };
        // Only the resolve pass reads the depth; the others bind none
        // (VIctory-NVIDIA c05b44b34: the image was bound as the depth before).
        let depth = match role {
            Role::Resolve => {
                let Some((seen, depth)) = entry(ResourceType::Srv, DEPTH) else {
                    once!(?role, "no stand-in for the indirect light: no depth to read");
                    return false;
                };
                if (seen.Width, seen.Height) != (of.Width, of.Height) {
                    once!(?role, "no stand-in for the indirect light: the depth is another size");
                    return false;
                }
                Some(depth)
            }
            Role::Radiance | Role::Air => None,
        };
        // (R32_UINT holding R9G9B9E5; R11G11B10_FLOAT.)
        let format = if role == Role::Resolve { 42 } else { 26 };
        let volume = of.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        if of.Format.0 != format || volume != (role == Role::Air) {
            once!(?role, format = of.Format.0, "no stand-in for the indirect light: another image");
            return false;
        }
        crate::ambient::after(list, role, &Views {
            image,
            depth,
            size: [of.Width as u32, of.Height],
            slices: u32::from(of.DepthOrArraySize),
        })
    }

    /// The view a shader of the bound pipeline reads through a table, at
    /// (root parameter, dwords into the table): its texture's or buffer's
    /// description and its place in the bound view heap. Tables made afresh
    /// for the draw are found where they were made (`ambient_tables`).
    fn table_view(
        &self,
        t: &crate::pipeline::Translated,
        compute: bool,
        kind: ResourceType,
        (slot, offset): (u8, u32),
    ) -> Option<(D3D12_RESOURCE_DESC, D3D12_GPU_DESCRIPTOR_HANDLE)> {
        let heap = (self.heaps[0] != 0).then(|| crate::descriptor::heap(self.heaps[0] as This).host()).flatten()?;
        t.used.iter().find(|u| {
            u.kind == kind && u.root == RootType::Table && (u.slot, u.table_offset_dwords) == (slot, offset)
        })?;
        let Some(Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else {
            return None;
        };
        // A view of the kind the shader reads there, or none (a shader view
        // bound where an unordered one is read was D3D12 error 646; from
        // VIctory-NVIDIA c05b44b34).
        let resource = match (kind, crate::descriptor::view(table + u64::from(offset) * 4)?) {
            (ResourceType::Srv, View::Shader(r, _)) | (ResourceType::Uav, View::Unordered(r, ..)) => r,
            _ => return None,
        };
        let start = match self.ambient_tables.iter().find(|m| m.0 == slot) {
            Some(m) => m.1,
            None => self.user_value(compute, slot, RootType::Table, 0),
        };
        let host = crate::resource::host_resource(resource as This)?;
        // SAFETY: a live resource.
        let desc = unsafe { host.GetDesc() };
        Some((desc, heap.gpu_handle((start + offset * 4) / 32)))
    }

    /// The place in the bound view heap of the view a shader of the bound
    /// pipeline reads through a table at (root parameter, dwords into the
    /// table), whatever it views (buffers too).
    fn table_handle(
        &self,
        t: &crate::pipeline::Translated,
        compute: bool,
        kind: ResourceType,
        (slot, offset): (u8, u32),
    ) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        let heap = (self.heaps[0] != 0).then(|| crate::descriptor::heap(self.heaps[0] as This).host()).flatten()?;
        t.used.iter().find(|u| {
            u.kind == kind && u.root == RootType::Table && (u.slot, u.table_offset_dwords) == (slot, offset)
        })?;
        let start = match self.ambient_tables.iter().find(|m| m.0 == slot) {
            Some(m) => m.1,
            None => self.user_value(compute, slot, RootType::Table, 0),
        };
        Some(heap.gpu_handle((start + offset * 4) / 32))
    }

    /// The light probe after a draw or dispatch (`crate::lightprobe`).
    fn light_probe(&mut self, list: &HostList, p: &HostPipeline, compute: bool) {
        use crate::lightprobe::{AVERAGE, BEFORE, LUX_IN, LUX_OUT, Role};
        let Some(stage) = p.stages.iter().find(|s| s.shader.probe.is_some()) else {
            return;
        };
        let t = stage.translated();
        let done = match (stage.shader.probe, compute) {
            (Some(Role::Exposure), false) => match (
                self.table_handle(t, false, ResourceType::Srv, AVERAGE),
                self.table_handle(t, false, ResourceType::Srv, BEFORE),
            ) {
                (Some(a), Some(b)) => crate::lightprobe::after_exposure(list, a, b),
                _ => {
                    once!("light probe: the exposure program's inputs are not where they were");
                    false
                }
            },
            (Some(Role::Lux), true) => match (
                self.table_handle(t, true, ResourceType::Srv, LUX_IN),
                self.table_handle(t, true, ResourceType::Uav, LUX_OUT),
            ) {
                (Some(a), Some(b)) => crate::lightprobe::after_lux(list, a, b),
                _ => {
                    once!("light probe: the lux program's views are not where they were");
                    false
                }
            },
            _ => false,
        };
        if done {
            self.host_pipeline = 0;
            self.host_roots[1] = 0;
        }
    }

    /// What a draw or dispatch runs, for the device-removed report
    /// (diagnostics): the pipeline, then per stage the user data it gets
    /// (with the view at that heap index, if one is), the host addresses
    /// of its root views and the views its tables name.
    #[cfg(feature = "diagnostics")]
    fn op_text(&self, kind: String, compute: bool) -> String {
        use std::fmt::Write;
        let Some(p) = self.host() else {
            return kind;
        };
        let mut text = format!("{kind} {}", p.name);
        // What it draws into (a dispatch writes through its views below).
        if !compute {
            let described = |t: usize| {
                crate::resource::host_made(t as This).map(|r| {
                    // SAFETY: a live resource.
                    let d = unsafe { r.GetDesc() };
                    format!("{t:#x} {}x{} f{}", d.Width, d.Height, d.Format.0)
                })
            };
            let targets: Vec<String> = self.targets.iter().filter_map(|&t| described(t)).collect();
            let _ = write!(text, " targets {targets:?} depth {:?} state [{}]", described(self.depth), p.state);
            // The title's scissor and viewport at this draw (the first of
            // each): the title draws what it sees through a
            // portal (a window, from inside a room) under the portal's
            // rectangle, and the listing did not say which draws those are.
            if let Some(r) = self.scissors.first() {
                let _ = write!(text, " scissor [{} {} {} {}]", r.left, r.top, r.right, r.bottom);
            }
            if let Some(v) = self.viewports.first() {
                let _ = write!(
                    text,
                    " viewport [{} {} {} {} depth {}..{}]",
                    v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth
                );
            }
        }
        let views = (self.heaps[0] != 0)
            .then(|| crate::descriptor::heap(self.heaps[0] as This).host())
            .flatten();
        for stage in &p.stages {
            let t = stage.translated();
            let _ = write!(text, " | {}:", stage.shader.hash);
            for u in &t.host.user_data {
                let v = match u.root {
                    RootType::Other(kind) => self.host_word(compute, kind, u.slot, u.dword, None),
                    _ => self.user_value(compute, u.slot, u.root, u.dword),
                };
                let _ = write!(text, " u{}={v:#x}", u.index);
                let index = if u.root == RootType::Table { v / 32 } else { v };
                if let Some(slot) = views.and_then(|h| h.describe_slot(index)) {
                    let _ = write!(text, " [heap {index}: {slot}]");
                }
            }
            for &(slot, _) in stage.root_cbvs.iter().chain(&stage.root_srvs).chain(&stage.root_uavs) {
                if let Some(Root::View(address)) = self.roots_ref(compute).get(usize::from(slot)) {
                    let host = crate::shadow::find(*address, 1)
                        .map(|s| (s.gpu(*address), s.left(*address)));
                    let _ = write!(text, " root{slot}={address:#x} host {host:#x?}");
                }
            }
        }
        let _ = write!(text, " tables {:?}", self.reads(compute));
        if !compute && !list_slots().is_empty() {
            text.push_str(&self.slots_text());
        }
        text
    }

    /// For the frame listing, after a draw whose shader `VICTORY_LIST_SLOTS`
    /// names: the heap slots it will pick textures from by index, and what
    /// the title and the host hold there (one `~slot` line each), with the
    /// words they were read from (`~raw` lines, to decode offline what is
    /// not decoded here).
    ///
    /// Where the slots are, for the title's character shaders
    /// (`PS_DeferredPedTexturedNC`, from their native code): in the small
    /// buffers and constants of the draw's own table (every word of those
    /// that names a texture view gets a line); in the material record, at
    /// the byte offset the draw's constants (table 1, dword 56) hold at
    /// 0x1c, of the buffer at table 0, dword 160; and in the record at the
    /// byte offset the second root constant holds of the buffer at table 0,
    /// dword 688. A word that is a small number by chance and names a
    /// texture gets a line too.
    #[cfg(feature = "diagnostics")]
    fn slots_text(&self) -> String {
        use std::fmt::Write;
        const MATERIALS: u32 = 160;
        const GLOBAL: u32 = 688;
        const DRAW_CONSTANTS: u32 = 56;
        let wanted = list_slots();
        let Some(p) = self.host() else {
            return String::new();
        };
        let Some(stage) = p.stages.iter().find(|s| wanted.iter().any(|w| s.shader.hash.starts_with(w.as_str())))
        else {
            return String::new();
        };
        let Some(heap) = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())
        else {
            return String::new();
        };
        let t = stage.translated();
        let mut text = String::new();
        let entry = |slot: u8, dwords: u32| -> Option<View> {
            let Some(Root::Table(table)) = self.roots_ref(false).get(usize::from(slot)) else {
                return None;
            };
            crate::descriptor::view(table + u64::from(dwords) * 4)
        };
        let mut material = None;
        for u in t.used.iter().filter(|u| u.root == RootType::Table && u.kind != ResourceType::Sampler) {
            let label = format!("s{}+{}", u.slot, u.table_offset_dwords);
            let Some(view) = entry(u.slot, u.table_offset_dwords) else {
                let _ = write!(text, "\n    ~table {label} no view");
                continue;
            };
            let range = match &view {
                View::Constant(address, size) => Some((*address, u64::from(*size))),
                other => crate::descriptor::host::buffer_range(other),
            };
            match range {
                // A small buffer or constants: its words.
                Some((address, len)) if len <= 2048 => {
                    Self::slot_words(&mut text, heap, &label, address, len as usize);
                    if u.slot == 1 && u.table_offset_dwords == DRAW_CONSTANTS && len >= 0x20 {
                        let mut word = [0u8; 4];
                        if crate::host::read_into((address + 0x1c) as *const u8, &mut word) {
                            material = Some(u32::from_le_bytes(word));
                        }
                    }
                }
                Some(_) => {}
                // A texture read through the table: the title slot it sits in.
                None => {
                    let Some(Root::Table(table)) = self.roots_ref(false).get(usize::from(u.slot)) else {
                        continue;
                    };
                    match heap.index(table + u64::from(u.table_offset_dwords) * 4) {
                        Some(index) => text.push_str(&Self::slot_line(heap, &format!("table:{label}"), 0, index)),
                        None => {
                            let _ = write!(text, "\n    ~table {label} title=[{}]", view_state(Some(&view)));
                        }
                    }
                }
            }
        }
        let uses = |slot: u8, dwords: u32| {
            t.used.iter().any(|u| u.root == RootType::Table && u.slot == slot && u.table_offset_dwords == dwords)
        };
        if let Some(at) = material
            && uses(0, MATERIALS)
            && let Some((base, len)) = entry(0, MATERIALS).as_ref().and_then(crate::descriptor::host::buffer_range)
        {
            let at = u64::from(at);
            let _ = write!(text, "\n    ~material record at {at:#x} of the buffer at {base:#x} bytes {len}");
            if at + 64 <= len {
                Self::slot_words(&mut text, heap, "M", base + at, 64);
            }
            if at + 1936 + 512 <= len {
                Self::slot_words(&mut text, heap, "M+1936", base + at + 1936, 512);
            }
        }
        if uses(0, GLOBAL)
            && let Some(slot) = t.used.iter().find(|u| u.root == RootType::Constants).map(|u| u.slot)
            && let Some(Root::Constants(words)) = self.roots_ref(false).get(usize::from(slot))
            && let Some(&at) = words.get(1)
            && let Some((base, len)) = entry(0, GLOBAL).as_ref().and_then(crate::descriptor::host::buffer_range)
        {
            let at = u64::from(at);
            let _ = write!(text, "\n    ~root constants {words:08x?}: record at {at:#x} of the buffer at {base:#x} bytes {len}");
            if at + 64 <= len {
                Self::slot_words(&mut text, heap, "G", base + at, 64);
            }
        }
        text
    }

    /// Up to 512 bytes of title memory at `address` as hex words (a `~raw`
    /// line), and a `~slot` line for every word of them that names a
    /// texture view in `heap`.
    #[cfg(feature = "diagnostics")]
    fn slot_words(text: &mut String, heap: &crate::descriptor::Heap, label: &str, address: u64, len: usize) {
        use std::fmt::Write;
        let mut bytes = vec![0u8; len.min(512) & !3];
        if bytes.is_empty() || !crate::host::read_into(address as *const u8, &mut bytes) {
            let _ = write!(text, "\n    ~raw {label} at {address:#x} bytes {len}: unreadable");
            return;
        }
        let words: Vec<u32> =
            bytes.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let _ = write!(text, "\n    ~raw {label} at {address:#x} bytes {len}:");
        for w in &words {
            let _ = write!(text, " {w:08x}");
        }
        for (i, &index) in words.iter().enumerate() {
            let names = index != 0
                && heap
                    .handle(index)
                    .and_then(crate::descriptor::view)
                    .as_ref()
                    .is_some_and(crate::descriptor::host::is_texture_view);
            if names {
                text.push_str(&Self::slot_line(heap, label, i * 4, index));
            }
        }
    }

    /// One `~slot` line: where the slot number was read (`from`, byte
    /// `at`), what the title's heap holds in slot `index` with the state
    /// of that texture ([`view_state`]), what the host slot was made from,
    /// and what the queue of textures picked by index knows of it.
    #[cfg(feature = "diagnostics")]
    fn slot_line(heap: &crate::descriptor::Heap, from: &str, at: usize, index: u32) -> String {
        let title = heap.handle(index).and_then(crate::descriptor::view);
        let host: String = heap
            .host()
            .and_then(|h| h.describe_slot(index))
            .unwrap_or_else(|| "none".into())
            .chars()
            .take(90)
            .collect();
        let queue = match heap.host() {
            Some(h) => h.texture_slot_state(index, crate::frame::current()),
            None => "no host heap".into(),
        };
        format!(
            "\n    ~slot from={from}+{at:#x} slot={index} title=[{}] host=[{host}] queue=[{queue}]",
            view_state(title.as_ref())
        )
    }

    /// A mesh draw under `VICTORY_MESH_TEST=scissor` rasterises one pixel:
    /// the scissors before it (`on`), the title's after it.
    fn mesh_scissor(&self, list: &HostList, on: bool) {
        if mesh_test() != 2 {
            return;
        }
        if on {
            let one = RECT { left: 0, top: 0, right: 1, bottom: 1 };
            crate::draw::scissors(list, &vec![one; self.scissors.len().max(1)]);
        } else if !self.scissors.is_empty() {
            crate::draw::scissors(list, &self.scissors);
        }
    }

    /// Runs a mesh dispatch of `x` groups on the host (the title's mesh
    /// programs are one-dimensional).
    pub(crate) fn dispatch_mesh(&mut self, list: &HostList, x: u32) {
        self.window = None;
        #[cfg(feature = "diagnostics")]
        self.trace("mesh", x, 0);
        let ran = mesh_test() != 1
            && mesh_kept(self.pipeline)
            && self.prepare_for(list, false, true)
            && match list.list.cast::<ID3D12GraphicsCommandList6>() {
                Ok(l6) => {
                    #[cfg(feature = "diagnostics")]
                    list.note_op(|| self.op_text(format!("mesh {x}"), false));
                    self.mesh_scissor(list, true);
                    #[cfg(feature = "diagnostics")]
                    if let Some(p) = self.host() {
                        list.ran_indirect(p.pso.as_raw() as usize, &p.name, crate::host::indirects::DIRECT, x, &self.user);
                    }
                    // (The host takes 65,535 groups in a dimension: more is
                    // undefined there.)
                    if x > 65_535 {
                        once!(x, "a mesh dispatch of more groups than the host takes: cut");
                    }
                    // SAFETY: an open list with everything set.
                    unsafe { l6.DispatchMesh(x.min(65_535), 1, 1) };
                    self.drew(list, self.host());
                    self.mesh_scissor(list, false);
                    DRAWN.fetch_add(1, Ordering::Relaxed);
                    true
                }
                Err(_) => false,
            };
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }

    /// The walls trace (`crate::host::walls_trace`): one log line per
    /// frame with the draws of its main pass (four or more colour targets)
    /// by scissor rectangle, and how often each of the title's culling
    /// programs was dispatched. The title clips what it draws
    /// through a window or door to that opening's rectangle while it holds
    /// the camera to be in a room (run 182, frame 1529: 1,386 draws under
    /// `531 0 1789 1337`); in a launch without the room's walls the same
    /// shot has no such rectangle (run 187, frame 1414). The line shows
    /// the frame in which that changes.
    fn walls_census(&self, p: &HostPipeline, compute: bool) {
        const CULL: [(&str, &str); 9] = [
            ("55679a0547649d0b", "tree"),
            ("89d08e561897d4e5", "tree_imposter"),
            ("9209777e8face9dd", "grass"),
            ("17af15c4015cb4b6", "prop"),
            ("fdd56d97a806bcca", "prop_nocull"),
            ("42f717f1b4d18e94", "simple"),
            ("1c4b3c0547e3e6fa", "slod"),
            ("9146291b38ea9ce1", "meshlet_args"),
            ("42683eebec081520", "depth_pyramid_cpu_occlusion"),
        ];
        type Census = (u64, std::collections::BTreeMap<[i32; 4], u32>, [u32; 9]);
        static CENSUS: std::sync::Mutex<Census> =
            std::sync::Mutex::new((u64::MAX, std::collections::BTreeMap::new(), [0; 9]));
        let frame = crate::frame::current();
        let mut census = CENSUS.lock().unwrap_or_else(|e| e.into_inner());
        if census.0 != frame {
            let draws: u32 = census.1.values().sum();
            if draws > 0 {
                let mut rects: Vec<([i32; 4], u32)> = census.1.iter().map(|(r, n)| (*r, *n)).collect();
                rects.sort_unstable_by_key(|r| std::cmp::Reverse(r.1));
                let scissors: Vec<String> = rects
                    .iter()
                    .take(5)
                    .map(|(r, n)| format!("{} {} {} {} x{n}", r[0], r[1], r[2], r[3]))
                    .collect();
                let counts = census.2;
                let culling: Vec<String> = CULL
                    .iter()
                    .zip(counts)
                    .filter(|(_, n)| *n > 0)
                    .map(|(c, n)| format!("{}={n}", c.1))
                    .collect();
                tracing::info!(
                    frame = census.0,
                    main_pass_draws = draws,
                    rectangles = rects.len(),
                    scissors = ?scissors,
                    culling = ?culling,
                    "walls trace: the frame's main pass by scissor rectangle, and its culling dispatches"
                );
            }
            census.0 = frame;
            census.1.clear();
            census.2 = [0; 9];
        }
        if compute {
            for (i, c) in CULL.iter().enumerate() {
                if p.stages.iter().any(|s| s.shader.hash.as_str() == c.0) {
                    census.2[i] += 1;
                }
            }
        } else if self.targets.iter().filter(|&&t| t != 0).count() >= 4 {
            let r = self.scissors.first().map_or([0; 4], |r| [r.left, r.top, r.right, r.bottom]);
            *census.1.entry(r).or_insert(0) += 1;
        }
    }

    /// The note the title's fill left of the table at `table` read by
    /// `group` (`crate::tablefill`), and the table's title slot: `None`
    /// without one, or if the group reads past what was filled.
    fn filled_note(&self, group: &TableGroup, table: u64) -> Option<(crate::tablefill::Note, u32)> {
        let heap = self.heap_of(table)?;
        let index = heap.index(table)?;
        let note = crate::tablefill::note(heap.start, index, table)?;
        if group.max_dword / 8 >= note.slots {
            crate::tablefill::count(crate::tablefill::Count::Short, 1);
            return None;
        }
        Some((note, index))
    }

    /// Whether the title's own host slots of the entries `group` reads of the
    /// table at title slot `first` (in the heap of `table`) still show their
    /// records: what [`State::own_table`] asks of a table left as it is (a
    /// slot a pass made null or holds back since is gone through again).
    fn still_shown(&self, group: &TableGroup, table: u64, first: u32) -> bool {
        let Some(heap) = self.heap_of(table) else {
            return false;
        };
        let Some(host) = heap.host() else {
            return false;
        };
        let at = heap.start + u64::from(first) * 32;
        group.entries.iter().all(|u| {
            let index = first + u.table_offset_dwords / 8;
            crate::tablereads::read(crate::tablereads::Site::StillShown, at + u64::from(u.table_offset_dwords) * 4, 12);
            // SAFETY: a slot of a table of the bound heap, in title memory.
            let words = crate::ownbuf::record_words(at + u64::from(u.table_offset_dwords) * 4);
            if words[0] == crate::descriptor::VIEW_TAG {
                host.quick_shows(index, crate::listcost::key_of(words))
            } else {
                host.shows_none(index)
            }
        })
    }

    /// What the title's fill noted of the views of the table of `n` slots at
    /// `table` in `heap` (`crate::tablefill`), if it covers them all.
    fn fresh_note(&self, heap: &crate::descriptor::Heap, table: u64, n: u32) -> Option<u64> {
        let index = heap.index(table)?;
        let note = crate::tablefill::note(heap.start, index, table)?;
        if n > note.slots {
            crate::tablefill::count(crate::tablefill::Count::Short, 1);
            return None;
        }
        Some(note.views)
    }

    fn roots_ref(&self, compute: bool) -> &Vec<Root> {
        if compute {
            &self.compute
        } else {
            &self.graphics
        }
    }

    /// Brings the entry `u` of a table of the title's own slots up to date
    /// for the draw: whether it is a texture's view (one that depends on the
    /// list's epoch, `crate::listcost`), and the textures its readiness
    /// depends on (`crate::moved`; none for a buffer's view).
    fn table_entry(&mut self, list: &HostList, u: &UsedResource, compute: bool, clock: &mut crate::tablecosts::Clock) -> (bool, crate::moved::Deps) {
        use crate::moved::Deps;
        use crate::tablecosts::Part;
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
            return (false, Deps::BOUND);
        };
        let handle = table + u64::from(u.table_offset_dwords) * 4;
        let Some(heap) = self.heap_of(handle) else {
            return (false, Deps::BOUND);
        };
        let (Some(host), Some(index)) = (heap.host(), heap.index(handle)) else {
            return (false, Deps::BOUND);
        };
        // Gone through before by the list, nothing changed it needs since,
        // and the title's slot still made from the record: only the slot
        // marked as a table's again (`crate::listcost`).
        if crate::listcost::on()
            && let Some(words) = crate::descriptor::record_at(handle)
        {
            if host.quick_shows(index, crate::listcost::key_of(words))
                && let Some((texture, deps)) = known_ready(&self.known, list, u.kind, words, || crate::descriptor::view(handle))
            {
                if texture {
                    host.texture_slot_tabled(index, true);
                } else {
                    host.slot_tabled(index);
                }
                clock.lap(Part::OwnSkipped);
                return (texture, deps);
            }
            crate::bindsplit::worked();
            let Some(view) = host.mirror(index, handle, true) else {
                return (false, Deps::BOUND);
            };
            clock.lap(Part::OwnMirror);
            let deps = readable_noted(&mut self.known, list, u.kind, words, &view);
            if crate::descriptor::host::is_texture_view(&view) {
                host.texture_slot_tabled(index, true);
            } else {
                host.slot_tabled(index);
            }
            clock.lap(Part::OwnReadable);
            return (texture_class(&view), deps);
        }
        crate::bindsplit::worked();
        let Some(view) = host.mirror(index, handle, true) else {
            return (false, Deps::BOUND);
        };
        let deps = class_deps(&view, readable(list, u.kind, &view));
        // Up to date by this draw: not the texture pass's to make.
        if crate::descriptor::host::is_texture_view(&view) {
            host.texture_slot_tabled(index, true);
        } else {
            host.slot_tabled(index);
        }
        (texture_class(&view), deps)
    }

    /// The table `group` reads as the title's fill wrote it into the host's
    /// slots (`crate::tablesfill`): bound at the title's own offset (the
    /// caller's default for a table not in `made`), so nothing of it is read,
    /// made or hashed here; what the draw reads through it is made ready in
    /// the list from the view each slot shows as made (stage B's work, as
    /// `table_entry` and `bind_run` do it). `Ok(false)`: the slot holds no
    /// table; `Err`: it goes the old way, for that reason.
    fn bind_filled(&mut self, list: &HostList, plan: &TablePlan, group: &TableGroup, compute: bool) -> Result<bool, crate::tablesfill::Why> {
        use crate::tablesfill::{Count, Why, count};
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(group.slot)) else {
            return Ok(false);
        };
        count(Count::Binds, 1);
        if !plan.rooted || group.has_cbv {
            return Err(Why::Constants);
        }
        // (Slots picked by an index: computed and checked, `rest`; or the
        // table goes the old way.)
        let picked = self.filled_picks(group, compute)?;
        let notes = crate::tablesfill::notes().ok_or(Why::Heap)?;
        let heap = self.heap_of(table).ok_or(Why::Heap)?;
        if heap.samplers() || heap.start != notes.start {
            return Err(Why::Heap);
        }
        let host = heap.host().ok_or(Why::Heap)?;
        let first = heap.index(table).filter(|_| (table - heap.start) % 32 == 0).ok_or(Why::Heap)?;
        let n = group.max_dword / 8 + 1;
        if first + n > host.count() || first + n > notes.count() {
            return Err(Why::Heap);
        }
        let (note, moved) = notes.first(first);
        // (Moved since the fill: with `crate::tablemoves` asked, judged after
        // the notes say every slot read is the fill's, by the global sum or
        // per copy of the slots read; without it, as before, first.)
        let per_copy = crate::tablemoves::wanted();
        if let Err(why) = crate::tablesfill::rule(
            note,
            moved && !per_copy,
            group.entries.iter().map(|u| (notes.slot(first + u.table_offset_dwords / 8), u.kind == ResourceType::Cbv)),
        ) {
            // (What a table no fill noted is: `crate::notfilled`.)
            if why == Why::NotFilled {
                crate::notfilled::not_filled(table, first, compute, host.shown_key(first));
            }
            return Err(why);
        }
        Self::picks_filled(notes, host, first, note, &picked)?;
        if per_copy {
            let reads = || group.entries.iter().filter(|u| u.kind != ResourceType::Cbv).map(|u| first + u.table_offset_dwords / 8).chain(picked.iter().map(|&k| first + k));
            if crate::tablemoves::moved(host, moved, reads()) {
                return Err(Why::Moved);
            }
            crate::tablemoves::taken(host, reads());
        }
        // The check: the table's records as the title has them now against
        // what each slot shows as made.
        if crate::tablesfill::check_bind_now() {
            count(Count::CheckedBinds, 1);
            for u in group.entries.iter().filter(|u| u.kind != ResourceType::Cbv) {
                let at = first + u.table_offset_dwords / 8;
                let words = crate::ownbuf::record_words(table + u64::from(u.table_offset_dwords) * 4);
                let key = u64::from(words[2]) << 32 | u64::from(words[1]);
                if words[0] != crate::descriptor::VIEW_TAG || key != host.shown_key(at) {
                    count(Count::CheckRecords, 1);
                    crate::tablesfill::fill_once!(at, ?words, shown = host.shown_key(at), "VICTORY_TABLES_AT_FILL_CHECK: a slot bound as the fill wrote it shows another record than the title's table");
                }
            }
        }
        let reads_once = crate::listcost::on();
        for u in group.entries.iter().filter(|u| u.kind != ResourceType::Cbv) {
            let at = first + u.table_offset_dwords / 8;
            let (view, words) = host.shown_view(at).ok_or(Why::Changed)?;
            count(Count::EntriesReadied, 1);
            if reads_once {
                if known_ready(&self.known, list, u.kind, words, || Some(view.clone())).is_none() {
                    readable_noted(&mut self.known, list, u.kind, words, &view);
                }
            } else {
                readable(list, u.kind, &view);
            }
            if crate::descriptor::host::is_texture_view(&view) {
                host.texture_slot_tabled(at, true);
            } else {
                host.slot_tabled(at);
            }
        }
        self.picks_ready(list, host, first, &picked);
        Ok(true)
    }

    /// Binds the table `group` reads by the run the title's fill left of it
    /// (`crate::bindholders`): its first `n` descriptors copied into dynamic
    /// slots of the list in one go, held by the list until it gives them
    /// back; then what the draw reads of it made ready in the list as a
    /// table made afresh has it (P1, P2: buffer copies brought up to date,
    /// textures uploaded and put in the read state). Its byte offset in the
    /// heap; `None`: the table goes the old way (counted why).
    fn bind_run(&mut self, list: &HostList, plan: &TablePlan, group: &TableGroup, compute: bool) -> Option<u32> {
        use crate::bindholders::{Count, count};
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(group.slot)) else {
            return None;
        };
        let n = group.max_dword / 8 + 1;
        // (A table gone the old way: why, and its slots.)
        let old = |why: Count| {
            count(why, 1);
            count(Count::OldSlots, group.entries.len() as u64);
            None
        };
        // (A constant buffer of the table reads nothing through it only where
        // constant buffers are root views.)
        if !plan.rooted || group.has_cbv || crate::port_cbv::on() || card_constants() {
            return old(Count::NotRooted);
        }
        // (A shader that picks slots by index reads the title's own.)
        if !group.indexed.is_empty() {
            return old(Count::Indexed);
        }
        let Some(heap) = self.heap_of(table).filter(|heap| !heap.samplers() && (table - heap.start) % 32 == 0) else {
            return old(Count::NoHeap);
        };
        let Some(host) = heap.host() else {
            return old(Count::NoHeap);
        };
        let Some(run) = crate::bindholders::run(table) else {
            #[cfg(feature = "diagnostics")]
            if crate::bindholders::check() && crate::bindholders::run_before(table) {
                count(Count::NoRunPast, 1);
            }
            return old(Count::NoRun);
        };
        if n as usize > run.slots.len() {
            return old(Count::Short);
        }
        let (same, changed) = run.current(n);
        if !same {
            if changed > 0 {
                return old(Count::Stale);
            }
            // (Counted there why: a buffer copy gone to the card, a host
            // copy let go since the fill.)
            count(Count::OldSlots, group.entries.len() as u64);
            return None;
        }
        if !host.batches() {
            return old(Count::NoBatch);
        }
        let heap_at = std::ptr::from_ref(heap) as usize;
        let run_at = std::sync::Arc::as_ptr(&run) as usize;
        // Bound by this list before (the same run): its slots again.
        let again = self.run_slots.get(&(table, n)).filter(|(at, _)| *at == run_at).map(|&(_, first)| first);
        let first = match again {
            Some(first) => {
                count(Count::BoundAgain, 1);
                first
            }
            None => {
                let Some(first) = host.dynamic(n) else {
                    return old(Count::NoRoom);
                };
                self.batched.push((heap_at, first, n));
                first
            }
        };
        let copying = crate::bindholders::cycles();
        let put = again.is_some() || crate::bindholders::put(host, first, &run, n);
        count(Count::PutCycles, crate::bindholders::cycles().wrapping_sub(copying));
        if !put {
            // A place made again since the fill: the slots made one by one.
            count(Count::PlaceMoved, 1);
            for (k, slot) in run.slots.iter().enumerate().take(n as usize) {
                match &slot.side {
                    Some(side) => host.make_at(first + k as u32, &side.view),
                    None => host.make_null(first + k as u32),
                }
            }
        }
        count(Count::Bound, 1);
        count(Count::BoundSlots, u64::from(n));
        #[cfg(feature = "diagnostics")]
        if again.is_none() && crate::bindholders::check() {
            crate::bindholders::check_run(&run, n);
        }
        // The title's own slots of this table are a table's, as of one made
        // afresh; a texture's leaves the queue of textures picked by index
        // once a recording (read: made where it is for a shader that picks it
        // all the same).
        let marking = crate::bindholders::cycles();
        let title_first = heap.index(table).filter(|first| first + n <= host.count());
        if let Some(title) = title_first {
            for k in (0..n).filter(|&k| n <= 64 || group.entry(k).is_some()) {
                host.slot_tabled(title + k);
                if !run.slots[k as usize].side.as_ref().is_some_and(|s| s.texture) {
                    continue;
                }
                let read = group.entry(k).is_some();
                if self.run_tabled.insert((heap_at, (title + k) | u32::from(read) << 31)) {
                    host.texture_slot_tabled(title + k, read);
                    if read {
                        host.mirror_after(list, title + k, table + u64::from(k) * 32);
                    }
                }
            }
        }
        // What the draw reads, made ready in the list. (Where a view's
        // resource is the host's own, kept current by its writer, nothing
        // would be left to do here for its slot: the test sits at this point.)
        let readying = crate::bindholders::cycles();
        count(Count::MarkCycles, readying.wrapping_sub(marking));
        let reads_once = crate::listcost::on();
        for u in group.entries.iter().filter(|u| u.kind != ResourceType::Cbv) {
            let k = u.table_offset_dwords / 8;
            let Some(side) = run.slots.get(k as usize).and_then(|s| s.side.as_ref()) else {
                continue;
            };
            count(Count::ReadyAsked, 1);
            if reads_once {
                if known_ready(&self.known, list, u.kind, side.words, || Some(side.view.clone())).is_some() {
                    count(Count::ReadySkipped, 1);
                } else {
                    readable_noted(&mut self.known, list, u.kind, side.words, &side.view);
                }
            } else {
                readable(list, u.kind, &side.view);
            }
        }
        count(Count::ReadyCycles, crate::bindholders::cycles().wrapping_sub(readying));
        if again.is_none() {
            self.run_slots.insert((table, n), (run_at, first));
            self.runs.push(run);
        }
        Some(first * 32)
    }

    /// For the census of `crate::moved`: every entry `group` reads of the
    /// table at `table` gone through whole, as before a table was kept;
    /// whether that changed anything in the list.
    #[cfg(feature = "diagnostics")]
    fn census_table(&self, list: &HostList, group: &TableGroup, table: u64) -> bool {
        let Some(heap) = self.heap_of(table) else {
            return false;
        };
        let Some(host) = heap.host() else {
            return false;
        };
        let tested = TESTED_DEPTH.get();
        let before = list.census_state();
        for u in &group.entries {
            let handle = table + u64::from(u.table_offset_dwords) * 4;
            if let Some(index) = heap.index(handle)
                && let Some(view) = host.mirror(index, handle, true)
            {
                readable(list, u.kind, &view);
            }
        }
        TESTED_DEPTH.set(tested);
        let changed = list.census_state() != before;
        crate::moved::count(crate::moved::Count::CensusTables, 1);
        crate::moved::count(crate::moved::Count::CensusTablesChanged, u64::from(changed));
        changed
    }

    /// Of the table at `table` as `group` reads it in the title's own slots:
    /// a hash of the records of the entries the shader names, and whether
    /// the title's own host slot of each shows its record (nothing, for a
    /// slot without a view). `None`: an entry lies in no bound heap.
    fn own_table(&self, group: &TableGroup, table: u64) -> Option<(u64, bool)> {
        let heap = self.heap_of(table)?;
        let host = heap.host()?;
        let mut hash = RecordHash::default();
        let mut shown = true;
        let mut hashed = 0u64;
        for u in &group.entries {
            let handle = table + u64::from(u.table_offset_dwords) * 4;
            let index = heap.index(handle)?;
            crate::tablereads::read(crate::tablereads::Site::OwnTable, handle, 12);
            // SAFETY: a descriptor slot of a bound heap, in title memory.
            let words = crate::ownbuf::record_words(handle);
            hash.add(words);
            hashed += 1;
            shown &= if words[0] == crate::descriptor::VIEW_TAG {
                host.shows_record(index, u64::from(words[2]) << 32 | u64::from(words[1]))
            } else {
                host.shows_none(index)
            };
        }
        crate::viewplace::table_hashed(hashed);
        Some((hash.0, shown))
    }

    /// Readies the table of `n` slots at `table` (title slot `title` on) where
    /// the title has it ([`tables_in_place`]): how many constant buffer views
    /// were made for it, or why it must be made afresh after all (nothing the
    /// draw depends on is changed then).
    ///
    /// - Every view of the table's whole range must be shown by the title's
    ///   own slot, whether the shader names it or not (a table made afresh
    ///   has them all: a shader may index past the entries its list of what
    ///   it reads names, and the view of a texture the title placed is not
    ///   made when the title writes it). One that is not shown is made now,
    ///   as a table made afresh makes the title's slot of what the draw
    ///   reads; a slot held back (a texture made a moment ago is shown when
    ///   the lists sent before it have run) is not waited for.
    /// - Every constant buffer in the range gets its view in the title's own
    ///   slot, of a copy of its bytes in the list's upload memory, filled
    ///   when the list is submitted. The slot is this list's alone until it
    ///   has run: another list that reads the same table meanwhile makes its
    ///   own afresh, in dynamic slots.
    #[allow(clippy::too_many_arguments)]
    fn table_in_place(
        &mut self,
        list: &HostList,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        group: &TableGroup,
        selected: &[u32],
        table: u64,
        title: u32,
        n: u32,
    ) -> Result<u64, TableCount> {
        // (Constant buffers given to the card another way go as before.)
        if n > IN_PLACE_SLOTS || crate::port_cbv::on() || card_constants() {
            return Err(TableCount::NotInPlace);
        }
        let heap_at = std::ptr::from_ref(heap) as usize;
        let mut constants = [(0u32, 0u64, 0u64, 0u32); IN_PLACE_CONSTANTS];
        let mut count = 0;
        for k in 0..n {
            let kind = group.entry(k).map(|u| u.kind);
            // (What the draw reads, as far as its list of what it reads says.)
            let read = kind.is_some() || selected.binary_search(&k).is_ok();
            let (handle, index) = (table + u64::from(k) * 32, title + k);
            let Some(words) = crate::descriptor::record_at(handle) else {
                // Nothing there: the title's slot reads nothing either.
                if !host.shows_none(index) {
                    host.mirror(index, handle, true);
                }
                continue;
            };
            let key = u64::from(words[2]) << 32 | u64::from(words[1]);
            if let Some((address, size)) = crate::descriptor::constant_record(words) {
                if count == IN_PLACE_CONSTANTS {
                    return Err(TableCount::NotInPlace);
                }
                constants[count] = (k, key, address, size);
                count += 1;
                continue;
            }
            if kind == Some(ResourceType::Cbv) {
                // A view read as a constant buffer: as before.
                return Err(TableCount::NotInPlace);
            }
            if host.shows_record(index, key) {
                #[cfg(feature = "diagnostics")]
                if crate::tablecensus::on() {
                    crate::tablecensus::found_shown(shown_elsewhere(host, index, handle));
                }
                continue;
            }
            match crate::descriptor::view(handle) {
                // (A constant buffer view kept as an entry of the views.)
                Some(View::Constant(..)) => return Err(TableCount::NotInPlace),
                Some(view) if read => {
                    // Read by this draw: not the texture pass's to make.
                    if crate::descriptor::host::is_texture_view(&view) {
                        host.texture_slot_tabled(index, true);
                    }
                    host.mirror_after(list, index, handle);
                    if !host.shows_record(index, key) {
                        return Err(TableCount::Unshown);
                    }
                }
                Some(_) => {
                    host.mirror(index, handle, true);
                    if !host.shows_record(index, key) {
                        return Err(TableCount::Unshown);
                    }
                }
                // A view of something the title let go of: null.
                None => {
                    host.mirror(index, handle, true);
                    if !host.shows_none(index) {
                        return Err(TableCount::Unshown);
                    }
                }
            }
        }
        let constants = &constants[..count];
        // The constant buffers' slots: all of them this list's, or none.
        if self.recording == 0 {
            self.recording = next_recording();
        }
        let me = claimer(self.recording);
        let mut taken = [0u32; IN_PLACE_CONSTANTS];
        let mut takes = 0;
        let mut refused = None;
        for &(k, key, ..) in constants {
            let index = title + k;
            match self.in_place.get(&(heap_at, index)) {
                Some(&shown) if shown == key => {}
                // The list read another record there: only a table of its
                // own can show this one beside it.
                Some(_) => refused = Some(TableCount::Claimed),
                None if host.claim(index, me) => {
                    taken[takes] = index;
                    takes += 1;
                }
                None => refused = Some(TableCount::Claimed),
            }
            if refused.is_some() {
                break;
            }
        }
        // (And upload memory for each, before anything is made.)
        let mut copies: [Option<(ID3D12Resource, u64, *mut u8)>; IN_PLACE_CONSTANTS] = [const { None }; IN_PLACE_CONSTANTS];
        if refused.is_none() {
            for (copy, &(k, _, _, size)) in copies.iter_mut().zip(constants) {
                if taken[..takes].contains(&(title + k)) {
                    *copy = list.scratch_held(u64::from(size));
                    if copy.is_none() {
                        refused = Some(TableCount::NotInPlace);
                        break;
                    }
                }
            }
        }
        if let Some(why) = refused {
            for &index in &taken[..takes] {
                host.unclaim(index, me);
            }
            return Err(why);
        }
        let mut made = 0;
        for (copy, &(k, key, address, size)) in copies.into_iter().zip(constants) {
            let index = title + k;
            // (One this list made before stays: its bytes are copied once.)
            let Some((buffer, gpu, to)) = copy else { continue };
            list.defer_constants(to, address as *const u8, size as usize, (heap_at, index));
            host.constant_in_place(index, key, &View::Constant(address, size), &buffer, gpu, size);
            self.in_place.insert((heap_at, index), key);
            made += 1;
        }
        // They are a table's, whatever they hold (as of a table made afresh).
        for k in 0..n {
            host.slot_tabled(title + k);
        }
        Ok(made)
    }

    /// The descriptors a shader reads through tables. Tables holding a
    /// constant buffer are made afresh for the draw in dynamic slots, with
    /// the constant data copied to upload memory when the list is
    /// submitted: the host wants constant buffers 256-byte aligned, the
    /// console only 16. Returns those tables' new byte offsets by root
    /// parameter; the other tables' slots are made from the title's.
    ///
    /// Within a list, the same table holding the same descriptors is made
    /// once: its constant data is copied at submission either way, and the
    /// big tables the world binds would otherwise take hundreds of slots per
    /// draw, wrapping the dynamic slots onto lists not yet submitted.
    /// What the tables of `plan` depend on now (`crate::bindsplit::Inputs`).
    fn table_inputs(&self, list: &HostList, plan: &TablePlan, compute: bool) -> crate::bindsplit::Inputs {
        let mut tables = Vec::with_capacity(plan.groups.len() + 2);
        for group in &plan.groups {
            tables.push(match self.roots_ref(compute).get(usize::from(group.slot)) {
                Some(&Root::Table(table)) => table,
                _ => 0,
            });
            for index in &group.indexed {
                let constant = self.user_value(compute, index.constant_slot, RootType::Constants, index.constant_dword);
                tables.push(u64::from(constant) | 1 << 32);
            }
        }
        crate::bindsplit::Inputs {
            plan: std::ptr::from_ref(plan) as usize,
            life: list.life(),
            epoch: list.epoch(),
            writes: list.writes(),
            cards: crate::cardonly::promotions(),
            heaps: self.heaps,
            tested: TESTED_DEPTH.get().0,
            tables,
        }
    }

    /// The tables of the stage at `place` of its pipeline ([`State::tables`]),
    /// or those of its walk before if nothing they depend on changed and the
    /// stage is `plain` (`crate::bindsplit`; `VICTORY_BIND_SAME`). Counted
    /// for the split; checked against a walk every so many
    /// (`VICTORY_BIND_SAME_CHECK`).
    fn stage_tables(&mut self, list: &HostList, place: usize, plan: &TablePlan, compute: bool, plain: bool) -> Few<(u8, u32), 16> {
        use crate::bindsplit::{Compared, Count, Part, count, lap};
        let split = crate::bindsplit::on();
        if plan.groups.is_empty() {
            let made = self.tables(list, plan, compute);
            lap(Part::Tables);
            return made;
        }
        count(Count::Stages, 1);
        let same = plain && place < self.walked.len() && crate::bindsplit::same();
        if !(plain && place < self.walked.len() && (split || same)) {
            let made = self.tables(list, plan, compute);
            lap(Part::Tables);
            return made;
        }
        count(Count::Eligible, 1);
        let inputs = self.table_inputs(list, plan, compute);
        let compared = crate::bindsplit::compare(self.walked[place].as_ref(), &inputs);
        count(
            match compared {
                Compared::Same => Count::Same,
                Compared::Moved => Count::SameMoved,
                Compared::Differs => Count::Differs,
            },
            1,
        );
        let mut check = None;
        if same && compared == Compared::Same {
            let every = crate::bindsplit::check_every();
            self.could_take += 1;
            if every > 0 && self.could_take % every == 0 {
                check = self.walked[place].clone();
            } else if let Some(before) = &self.walked[place] {
                count(Count::Taken, 1);
                let (tested, read) = TESTED_DEPTH.get();
                TESTED_DEPTH.set((tested, read || before.depth));
                let mut made = Few::default();
                for &m in &before.made {
                    made.push(m);
                }
                lap(Part::Tables);
                return made;
            }
        }
        let (tested, read) = TESTED_DEPTH.get();
        TESTED_DEPTH.set((tested, false));
        let work = crate::bindsplit::work();
        let made = self.tables(list, plan, compute);
        let depth = TESTED_DEPTH.get().1;
        TESTED_DEPTH.set((tested, read || depth));
        let after = (list.epoch(), list.writes(), crate::cardonly::promotions());
        if let Some(taken) = &check {
            count(Count::Checked, 1);
            let differences = crate::bindsplit::differences(taken, &made, depth, after);
            if !differences.is_empty() {
                count(Count::CheckDiffers, 1);
                once!(?differences, taken = ?taken.made, walked = ?&made[..], "VICTORY_BIND_SAME_CHECK: a stage's tables taken again would have differed from its walk");
            }
            if crate::bindsplit::work() != work {
                count(Count::CheckWork, 1);
            }
        }
        // (As the walk left the list: the next stage's walk asks of it then.)
        self.walked[place] = if made.iter().any(|m| m.1 == u32::MAX) {
            None
        } else {
            Some(crate::bindsplit::Walked {
                inputs: crate::bindsplit::Inputs { epoch: after.0, writes: after.1, cards: after.2, ..inputs },
                made: made.to_vec(),
                depth,
            })
        };
        lap(Part::Tables);
        made
    }

    pub(crate) fn tables(
        &mut self,
        list: &HostList,
        plan: &TablePlan,
        compute: bool,
    ) -> Few<(u8, u32), 16> {
        use crate::tablecosts::Part;
        let _proof = crate::viewplace::in_tables();
        let mut clock = crate::tablecosts::Clock::start();
        let census = crate::tablecensus::on().then(std::time::Instant::now);
        let (mut census_making, mut census_plain) = (0u64, 0u64);
        let mut fresh = [0u64; 4];
        let selected_slot = |mask: &[u64; 4], slot: u8| mask[usize::from(slot / 64)] & (1u64 << (slot % 64)) != 0;
        for group in &plan.groups {
            let slot = group.slot;
            // (With constants as root views, and asked for: every table by
            // what its views are, `crate::rootcb::fresh_on`.)
            let needs_snapshot = group.has_cbv
                || (plan.rooted && crate::rootcb::fresh_on())
                || match self.roots_ref(compute).get(usize::from(slot)) {
                    Some(&Root::Table(table)) => self.heap_of(table).is_some_and(|heap| {
                        heap.host()
                            .is_some_and(|host| group.needs_snapshot(heap, host.count(), table))
                    }),
                    _ => false,
                };
            if needs_snapshot {
                fresh[usize::from(slot / 64)] |= 1u64 << (slot % 64);
            } else if census.is_some() {
                census_plain += u64::from(matches!(self.roots_ref(compute).get(usize::from(slot)), Some(Root::Table(_))));
            }
        }
        // Tables the title's fill left a run of (`crate::bindholders`): copied
        // into dynamic slots of the list in one go and bound there; nothing
        // below goes through them.
        let mut mapped = [0u64; 4];
        let mut run_made: Few<(u8, u32), 8> = Few::default();
        if crate::bindholders::used() {
            let began = crate::bindholders::cycles();
            for group in &plan.groups {
                if let Some(offset) = self.bind_run(list, plan, group, compute) {
                    mapped[usize::from(group.slot / 64)] |= 1u64 << (group.slot % 64);
                    run_made.push((group.slot, offset));
                    crate::portline::add(crate::portline::Fig::RunsBound, 1);
                }
            }
            for (f, m) in fresh.iter_mut().zip(mapped) {
                *f &= !m;
            }
            crate::bindholders::count(crate::bindholders::Count::BindCycles, crate::bindholders::cycles().wrapping_sub(began));
        }
        // Tables the title's fill wrote into the host's slots
        // (`crate::tablesfill`): bound at the title's own offset, what they
        // read made ready, and nothing below goes through them.
        if crate::tablesfill::used() {
            let began = crate::tablesfill::cycles();
            for group in &plan.groups {
                if selected_slot(&mapped, group.slot) {
                    continue;
                }
                // (Sampler tables and tables given from outside,
                // `crate::tablesrest`: bound, or counted there why not.)
                match self.bind_rest(list, plan, group, compute) {
                    rest::Rest::Not => {}
                    rest::Rest::Bound => {
                        mapped[usize::from(group.slot / 64)] |= 1u64 << (group.slot % 64);
                        continue;
                    }
                    rest::Rest::Fell => continue,
                }
                match self.bind_filled(list, plan, group, compute) {
                    Ok(false) => {}
                    Ok(true) => {
                        mapped[usize::from(group.slot / 64)] |= 1u64 << (group.slot % 64);
                        crate::tablesfill::bound_at_fill();
                    }
                    Err(why) => crate::tablesfill::fell_back(why),
                }
            }
            for (f, m) in fresh.iter_mut().zip(mapped) {
                *f &= !m;
            }
            crate::tablesfill::count(crate::tablesfill::Count::BindCycles, crate::tablesfill::cycles().wrapping_sub(began));
        }
        clock.lap(Part::Runs);
        // Who reads, and as what, as far as [`readable`] goes by it.
        let reader = (std::ptr::from_ref(plan) as usize, plan.direct.len(), STORES.get(), TESTED_DEPTH.get().0);
        // The tables of the title's own slots ([`own_tables_once`]): one
        // this reader had brought up to date, with nothing changed in the
        // list since and every slot still showing its record, is left as it
        // is (`ready`); the others are remembered when their entries are
        // gone through below (`noted`: root parameter, key, whether a view
        // of the tested depth target was read).
        let mut ready = [0u64; 4];
        let mut noted: Few<(u8, (u64, usize, u64), bool, bool, u64, crate::moved::TableDeps), 8> = Few::default();
        let buffer_tables = crate::listcost::buffer_tables_on();
        // Tables the title's fill noted (`crate::tablefill`): one of the same
        // views this reader brought up to date at the list's present epoch
        // is bound in its place (`redirected`: root parameter, its byte
        // offset); the others, once brought up to date below, are noted by
        // their views (`learn`: root parameter, note, title slot).
        let fill = crate::tablefill::used() && plan.rooted;
        let mut redirected: Few<(u8, u32), 8> = Few::default();
        let mut learn: Few<(u8, crate::tablefill::Note, u32), 8> = Few::default();
        if own_tables_once() {
            for group in &plan.groups {
                let slot = group.slot;
                // (What a shader writes through is declared at every draw.)
                if selected_slot(&fresh, slot) || group.has_uav || selected_slot(&mapped, slot) {
                    continue;
                }
                let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else {
                    continue;
                };
                // (A shader that picks slots by index reads past what it
                // names: its table is its own.)
                let filled = if fill && group.indexed.is_empty() { self.filled_note(group, table) } else { None };
                if let Some((note, index)) = filled
                    && let Some((first, depth, textures)) = self.by_views.ready(note, std::ptr::from_ref(group) as usize, list.epoch(), reader)
                    && self.still_shown(group, table, first)
                {
                    if depth {
                        TESTED_DEPTH.set((reader.3, true));
                    }
                    // Its own slots are a table's as `table_entry` marks them:
                    // a texture's out of the queue of those picked by index
                    // (the draw brought that texture up to date through the
                    // other table), the others as a table's lately.
                    if let Some(host) = self.heap_of(table).and_then(|heap| heap.host()) {
                        for (e, u) in group.entries.iter().enumerate() {
                            let at = index + u.table_offset_dwords / 8;
                            if textures >> e & 1 != 0 {
                                host.texture_slot_tabled(at, true);
                            } else {
                                host.slot_tabled(at);
                            }
                        }
                    }
                    ready[usize::from(slot / 64)] |= 1u64 << (slot % 64);
                    redirected.push((slot, first * 32));
                    table_count(TableCount::OwnAsked, 1);
                    table_count(TableCount::OwnAgain, 1);
                    crate::tablefill::count(crate::tablefill::Count::Redirected, 1);
                    crate::tablefill::count(crate::tablefill::Count::Same, u64::from(first == index));
                    continue;
                }
                let Some((hash, shown)) = self.own_table(group, table) else {
                    continue;
                };
                let key = (table, std::ptr::from_ref(group) as usize, hash);
                table_count(TableCount::OwnAsked, 1);
                // (Of buffer views alone: until the list writes title memory.)
                let buffers_ready = || buffer_tables && self.buffer_tables.ready(&key, &known_now(list), reader);
                // (At another epoch, kept while none of its textures moved
                // and the list wrote no title memory, `crate::moved`.)
                let own = match self.own_tables.ready(&key, &known_now(list), reader, |life, at, keys| list.unmoved(life, at, keys)) {
                    OwnReady::Ready(depth) => Some(depth),
                    OwnReady::Kept(depth) => {
                        if shown {
                            crate::moved::count(crate::moved::Count::TablesKept, 1);
                            #[cfg(feature = "diagnostics")]
                            if crate::moved::census() {
                                self.census_table(list, group, table);
                            }
                        }
                        Some(depth)
                    }
                    OwnReady::Moved => {
                        crate::moved::count(crate::moved::Count::TablesMoved, 1);
                        None
                    }
                    OwnReady::No => None,
                };
                match own.or_else(|| buffers_ready().then_some(false)).filter(|_| shown) {
                    Some(depth) => {
                        if depth {
                            TESTED_DEPTH.set((reader.3, true));
                        }
                        ready[usize::from(slot / 64)] |= 1u64 << (slot % 64);
                        table_count(TableCount::OwnAgain, 1);
                    }
                    None => {
                        noted.push((slot, key, false, false, 0, crate::moved::TableDeps::default()));
                        // (Its texture entries are known once gone through:
                        // a mask of 64 entries at most.)
                        if let Some((note, index)) = filled
                            && group.entries.len() <= 64
                        {
                            learn.push((slot, note, index));
                        }
                    }
                }
            }
        }
        clock.lap(Part::OwnCheck);
        // The buffer views' slots of each table gone through, made together
        // (`HostHeap::mirror_buffers`): `table_entry` then finds them made.
        if own_slots_batch() {
            let mut slots = Vec::new();
            for note in noted.iter() {
                let Some(group) = plan.groups.iter().find(|g| g.slot == note.0) else {
                    continue;
                };
                let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(note.0)) else {
                    continue;
                };
                if group.entries.len() < 2 {
                    continue;
                }
                let Some(heap) = self.heap_of(table) else {
                    continue;
                };
                let Some(host) = heap.host() else {
                    continue;
                };
                slots.clear();
                for u in &group.entries {
                    let handle = table + u64::from(u.table_offset_dwords) * 4;
                    if let Some(index) = heap.index(handle) {
                        slots.push((index, handle));
                    }
                }
                let n = host.mirror_buffers(&slots);
                crate::portline::add(crate::portline::Fig::SlotsMirrored, n as u64);
                crate::moved::count(crate::moved::Count::SlotsBatched, n as u64);
            }
            clock.lap(Part::OwnMirror);
        }
        for &(g, e) in &plan.direct {
            let group = &plan.groups[g];
            if selected_slot(&fresh, group.slot) || selected_slot(&ready, group.slot) || selected_slot(&mapped, group.slot) {
                continue;
            }
            match noted.iter_mut().find(|note| note.0 == group.slot) {
                Some(note) => {
                    let before = TESTED_DEPTH.get();
                    TESTED_DEPTH.set((before.0, false));
                    let (texture, deps) = self.table_entry(list, &group.entries[e], compute, &mut clock);
                    let depth = TESTED_DEPTH.get().1;
                    note.2 |= depth;
                    note.3 |= texture;
                    note.5.add(deps);
                    if e < 64 {
                        note.4 |= u64::from(texture) << e;
                    }
                    TESTED_DEPTH.set((before.0, before.1 || depth));
                }
                None => {
                    self.table_entry(list, &group.entries[e], compute, &mut clock);
                }
            }
        }
        // (At the epoch as it is now: what going through them changed itself
        // need not be done again.)
        for &(slot, key, depth, texture, textures, deps) in noted.iter() {
            self.own_tables.note(key, &known_now(list), reader, depth, deps);
            if buffer_tables && !texture && !depth {
                self.buffer_tables.note(key, &known_now(list), reader);
            }
            if let Some(&(_, note, index)) = learn.iter().find(|l| l.0 == slot) {
                // (`key.1` is the group of entries read.)
                self.by_views.note(note, key.1, index, list.epoch(), reader, depth, textures);
                crate::tablefill::count(crate::tablefill::Count::Learnt, 1);
            }
        }
        clock.lap(Part::Own);
        let mut made = Few::default();
        for &r in redirected.iter() {
            made.push(r);
        }
        for &r in run_made.iter() {
            made.push(r);
        }
        for group in &plan.groups {
            let slot = group.slot;
            if !selected_slot(&fresh, slot) {
                continue;
            }
            let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else {
                continue;
            };
            let entries = &group.entries;
            let Some(heap) = self.heap_of(table) else {
                continue;
            };
            if heap.samplers() || (table - heap.start) % 32 != 0 {
                continue;
            }
            let Some(host) = heap.host() else {
                continue;
            };
            let mut selected: Vec<u32> = group
                .indexed
                .iter()
                .map(|index| {
                    let constant = self.user_value(
                        compute,
                        index.constant_slot,
                        RootType::Constants,
                        index.constant_dword,
                    );
                    // The shader adds i32 byte offsets and shifts by 5.
                    index.byte_offset.wrapping_add(constant << index.shift) / 32
                })
                .collect();
            selected.sort_unstable();
            selected.dedup();
            let n = (group.max_dword / 8).max(selected.last().copied().unwrap_or(0)) + 1;
            let last = table.checked_add(u64::from(n - 1) * 32);
            if n > crate::descriptor::host::DYNAMIC
                || last.and_then(|handle| heap.index(handle)).is_none()
            {
                once!(slot, n, "fresh descriptor table exceeds the available span");
                continue;
            }
            // With constants as root views (`crate::rootcb`) a table is its
            // views: a constant buffer's record does not tell two tables
            // apart, and its slot is made to read nothing below. And past
            // the host's own slots of the title's heap nothing of a table is
            // the list's concern but those views, so one with the same views
            // is the same table wherever the title wrote it.
            // (A table with a constant buffer the shader still reads through
            // the heap is made with it, as before.)
            let rooted = plan.rooted && !group.has_cbv;
            let anywhere =
                rooted && (crate::rootcb::fresh_on() || heap.index(table).is_none_or(|first| first + n > host.count()));
            // The table and what its entries hold (record words); of one the
            // title's fill noted, what the note says of its views.
            let noted_views = if anywhere && crate::tablefill::used() { self.fresh_note(heap, table, n) } else { None };
            let key = if let Some(views) = noted_views {
                crate::tablefill::count(crate::tablefill::Count::FreshKeyed, 1);
                (0, n, views ^ FILL_KEY)
            } else {
                let mut h = RecordHash::default();
                for k in 0..n {
                    let at = table + u64::from(k) * 32;
                    crate::tablereads::read(crate::tablereads::Site::MadeAfresh, at, 12);
                    // SAFETY: a descriptor slot in title memory.
                    let words = crate::ownbuf::record_words(at);
                    if rooted && crate::descriptor::constant_record(words).is_some() {
                        h.add([k, u32::MAX, 0]);
                    } else {
                        h.add(words);
                    }
                }
                crate::viewplace::table_hashed(u64::from(n));
                (if anywhere { 0 } else { table }, n, h.0)
            };
            table_count(TableCount::Asked, 1);
            let mut known = self.fresh_tables.get(&key).map(|known| known.first);
            clock.lap(Part::Key);
            if known.is_some() {
                if anywhere {
                    crate::rootcb::count(crate::rootcb::Count::Elsewhere);
                }
                table_count(TableCount::Again, 1);
                if census.is_some() {
                    crate::tablecensus::again();
                }
            }
            // Not the list's yet: where the title has it, if its own slots
            // show its views and its constant buffers' slots are free
            // ([`tables_in_place`]); the title's slots the draw reads through
            // it are then marked as a table's below, as its views are read.
            let mut placed = None;
            if known.is_none()
                && tables_in_place()
                && !rooted
                && let Some(title) = heap.index(table).filter(|first| first + n <= host.count())
            {
                match self.table_in_place(list, heap, host, group, &selected, table, title, n) {
                    Ok(constants) => {
                        self.fresh_tables.insert(key, FreshTable { first: title, epoch: 0, ready: Vec::new() });
                        table_count(TableCount::InPlace, 1);
                        table_count(TableCount::InPlaceConstants, constants);
                        (known, placed) = (Some(title), Some(title));
                    }
                    Err(why) => table_count(why, 1),
                }
                clock.lap(Part::InPlace);
            }
            if let Some(first) = known {
                // This reader had it brought up to date, and nothing in the
                // list changed since: nothing to do again.
                let once = ready_once() && selected.is_empty() && !group.has_uav;
                if once
                    && let Some(known) = self.fresh_tables.get(&key)
                    && known.epoch == list.epoch()
                    && let Some((_, depth)) = known.ready.iter().find(|(r, _)| *r == reader)
                {
                    if *depth {
                        TESTED_DEPTH.set((reader.3, true));
                    }
                    made.push((slot, first * 32));
                    clock.lap(Part::Again);
                    continue;
                }
                crate::bindsplit::worked();
                let depth_before = TESTED_DEPTH.get();
                TESTED_DEPTH.set((depth_before.0, false));
                for u in entries.iter().filter(|u| u.kind != ResourceType::Cbv) {
                    let handle = table + u64::from(u.table_offset_dwords) * 4;
                    // A table taken in place just now: a view this list made
                    // readable before is not gone through again (a table
                    // made afresh has that of `make_listed`), and the title's
                    // slot of a texture the draw reads leaves the queue of
                    // textures picked by index, as `table_entry` has it.
                    if let Some(title) = placed {
                        if readable_once(&mut self.ready_views, list, u.kind, handle) == Some(true) {
                            host.texture_slot_tabled(title + u.table_offset_dwords / 8, true);
                        }
                    } else if crate::listcost::on()
                        && let Some(words) = crate::descriptor::record_at(handle)
                    {
                        if known_ready(&self.known, list, u.kind, words, || crate::descriptor::view(handle)).is_none()
                            && let Some(view) = crate::descriptor::view(handle)
                        {
                            readable_noted(&mut self.known, list, u.kind, words, &view);
                        }
                    } else if let Some(view) = crate::descriptor::view(handle) {
                        readable(list, u.kind, &view);
                    }
                }
                for k in selected {
                    if group.entry(k).is_some() {
                        continue;
                    }
                    let handle = table + u64::from(k) * 32;
                    if let Some(view) = crate::descriptor::view(handle)
                        && let Some(kind) = view_kind(&view)
                    {
                        readable(list, kind, &view);
                        if let Some(title) = placed
                            && crate::descriptor::host::is_texture_view(&view)
                        {
                            host.texture_slot_tabled(title + k, true);
                        }
                    }
                }
                let depth = TESTED_DEPTH.get().1;
                TESTED_DEPTH.set((depth_before.0, depth_before.1 || depth));
                if once && let Some(known) = self.fresh_tables.get_mut(&key) {
                    // (The epoch as it is now: what this changed itself it
                    // need not do again.)
                    let epoch = list.epoch();
                    if known.epoch != epoch {
                        known.epoch = epoch;
                        known.ready.clear();
                    }
                    if known.ready.len() < 16 {
                        known.ready.push((reader, depth));
                    }
                }
                made.push((slot, first * 32));
                clock.lap(Part::Again);
                continue;
            }
            // In one go (`table_batch`): its slots are held by the list
            // and given back another way.
            let list_views = crate::descriptor::host::list_views();
            let batch = list_views
                && n as usize <= crate::descriptor::host::BATCH_SLOTS
                && crate::descriptor::host::table_batch()
                && host.batches();
            let taken = if batch {
                let first = host.dynamic(n);
                if let Some(first) = first {
                    self.batched.push((std::ptr::from_ref(heap) as usize, first, n));
                }
                first
            } else {
                self.reserve_dynamic(heap, host, n)
            };
            let Some(first) = taken else {
                // No room: the draw must not run with the title's own
                // offsets (slots never made for it); `bind` drops it.
                made.push((slot, u32::MAX));
                continue;
            };
            self.fresh_tables.insert(key, FreshTable { first, epoch: 0, ready: Vec::new() });
            let census_began = census.map(|_| std::time::Instant::now());
            // The title's own slots of this table: what the draw reads of
            // them it brings up to date here, in the dynamic slots.
            let title_first = heap.index(table).filter(|first| first + n <= host.count());
            // They are such a table's, whatever they hold. (Of a big one,
            // which may lie over slots shaders pick by index, only the ones
            // the shader names.)
            if let Some(title) = title_first {
                for k in (0..n).filter(|&k| n <= 64 || group.entry(k).is_some()) {
                    host.slot_tabled(title + k);
                }
            }
            if self.recording == 0 {
                self.recording = next_recording();
            }
            let recording = self.recording;
            let (mut constants, mut listed_slots) = (false, 0u64);
            clock.lap(Part::Reserve);
            use crate::descriptor::host::Filled;
            let mut batched_room;
            let batched: &[Option<Filled>] = if batch {
                batched_room = [None; crate::descriptor::host::BATCH_SLOTS];
                let mut records = [[0u32; 3]; crate::descriptor::host::BATCH_SLOTS];
                for (k, record) in records.iter_mut().enumerate().take(n as usize) {
                    crate::tablereads::read(crate::tablereads::Site::MadeAfresh, table + k as u64 * 32, 12);
                    // SAFETY: a descriptor slot in title memory.
                    *record = crate::ownbuf::record_words(table + k as u64 * 32);
                    // (Bound as a root view: the slot reads nothing.)
                    if rooted && crate::descriptor::constant_record(*record).is_some() {
                        *record = [0; 3];
                    }
                }
                // A constant buffer's copy, as below: upload memory of the
                // list's, filled when it is submitted. (Constant buffers given
                // to the card another way are made slot by slot.)
                let heap_at = std::ptr::from_ref(heap) as usize;
                let mut copy = |k: u32, address: u64, size: u32| {
                    let (buffer, gpu, to) = list.scratch_held(u64::from(size))?;
                    list.defer_constants(to, address as *const u8, size as usize, (heap_at, first + k));
                    Some((buffer, gpu))
                };
                let plain = !crate::port_cbv::on() && !card_constants();
                let copies: Option<&mut dyn FnMut(u32, u64, u32) -> Option<(ID3D12Resource, u64)>> = if plain { Some(&mut copy) } else { None };
                host.make_listed_all(recording, first, &records[..n as usize], &mut batched_room[..n as usize], &mut self.held, copies);
                table_count(TableCount::Batched, 1);
                clock.skip();
                &batched_room
            } else {
                &[]
            };
            // The whole range: a shader may index past the entries its
            // used-resource list names (descriptor arrays).
            for k in 0..n {
                let index = first + k;
                // A view this list has made before: its descriptor copied,
                // and nothing more if nothing changed in the list since.
                let words = if list_views { crate::descriptor::record_at(table + u64::from(k) * 32) } else { None };
                // (In one go: made already, or left for the code below.)
                let listed = match batched.get(k as usize) {
                    Some(Some(Filled::Listed(listed))) => Some(*listed),
                    Some(Some(Filled::Constant)) => {
                        constants = true;
                        continue;
                    }
                    Some(Some(Filled::Null)) => {
                        if group.entry(k).is_some() {
                            once!(slot, "a table entry without a view");
                        }
                        continue;
                    }
                    Some(None) => None,
                    None => words.and_then(|words| host.make_listed(recording, words, index)),
                };
                if let (Some(words), Some(mut listed)) = (words, listed) {
                    clock.skip();
                    listed_slots += 1;
                    let kind = group
                        .entry(k)
                        .map(|u| u.kind)
                        .or_else(|| selected.binary_search(&k).ok().and(listed.kind));
                    let was = (listed.ready, listed.tabled);
                    if let Some(kind) = kind {
                        let tested = TESTED_DEPTH.get();
                        let reads_once = crate::listcost::on();
                        if kind == ResourceType::Srv && listed.ready.0 == list.epoch() && listed.ready.1 == tested.0 {
                            if listed.ready.2 {
                                TESTED_DEPTH.set((tested.0, true));
                            }
                        } else if reads_once
                            && known_ready(&self.known, list, kind, words, || crate::descriptor::host::listed_view(recording, words)).is_some()
                        {
                            // Gone through before, nothing changed it needs.
                        } else if let Some(view) = crate::descriptor::host::listed_view(recording, words) {
                            TESTED_DEPTH.set((tested.0, false));
                            let deps = readable(list, kind, &view);
                            let depth = TESTED_DEPTH.get().1;
                            TESTED_DEPTH.set((tested.0, tested.1 || depth));
                            if reads_once {
                                note_known(&mut self.known, list, kind, words, &view, depth, deps);
                            }
                            if kind == ResourceType::Srv {
                                listed.ready = (list.epoch(), tested.0, depth);
                            }
                        }
                    }
                    clock.lap(Part::Readable);
                    if let Some(title) = title_first
                        && listed.texture
                        && listed.tabled != Some((title + k, kind.is_some()))
                    {
                        listed.tabled = Some((title + k, kind.is_some()));
                        host.texture_slot_tabled(title + k, kind.is_some());
                        if kind.is_some() {
                            host.mirror_after(list, title + k, table + u64::from(k) * 32);
                        }
                    }
                    if was != (listed.ready, listed.tabled) {
                        crate::descriptor::host::note_listed(recording, words, listed);
                    }
                    clock.lap(Part::Title);
                    continue;
                }
                clock.skip();
                let used = group.entry(k);
                match crate::descriptor::view(table + u64::from(k) * 32) {
                    Some(View::Constant(..)) if rooted => {
                        // Bound as a root view: the slot reads nothing.
                        host.null_constant(index);
                        clock.lap(Part::Constant);
                        continue;
                    }
                    Some(View::Constant(address, size)) => {
                        constants = true;
                        // Renderer port 5: title memory in place is the
                        // card's to read where it is; nothing is copied.
                        if crate::port_cbv::in_place_on() {
                            match crate::shadow::find(address, u64::from(size)).filter(|s| s.in_place()) {
                                Some(shadow) => {
                                    if host.constant_raw_at(index, &shadow.buffer, shadow.gpu(address), size) {
                                        crate::port_cbv::in_place(size);
                                        continue;
                                    }
                                    crate::port_cbv::copied(false);
                                }
                                None => crate::port_cbv::copied(true),
                            }
                        }
                        // In a copy in the card's memory ([`card_constants`]):
                        // bound there, brought up to date with the copy.
                        if card_constants()
                            && let Some(shadow) = crate::shadow::peek(address, u64::from(size)).filter(|s| s.carded())
                            && card_constant_fits(shadow.gpu(address), shadow.left(address), size)
                        {
                            #[cfg(feature = "diagnostics")]
                            crate::bufmap::reading(crate::bufmap::Read::Constants);
                            shadow.refresh(list, address, u64::from(size));
                            host.constant_at(index, &shadow.buffer, shadow.gpu(address), size);
                            CARD_CONSTANTS.fetch_add(1, Ordering::Relaxed);
                        } else {
                            let Some((buffer, gpu, to)) = list.scratch_held(u64::from(size)) else {
                                host.null_constant(index);
                                continue;
                            };
                            let slot = (std::ptr::from_ref(heap) as usize, index);
                            list.defer_constants(to, address as *const u8, size as usize, slot);
                            host.constant_at(index, &buffer, gpu, size);
                        }
                        clock.lap(Part::Constant);
                        continue;
                    }
                    Some(view) => {
                        host.make_at(index, &view);
                        let kind = used.map(|u| u.kind).or_else(|| {
                            selected.binary_search(&k).ok().and_then(|_| view_kind(&view))
                        });
                        if let Some(kind) = kind {
                            readable(list, kind, &view);
                        }
                        // The title's slot is a table's: out of the queue
                        // of textures picked by index if the draw read it
                        // (its texture is up to date now), and made in
                        // place as the texture pass would have made it,
                        // for a shader that picks it by index all the same.
                        if let Some(title) = title_first
                            && crate::descriptor::host::is_texture_view(&view)
                        {
                            host.texture_slot_tabled(title + k, kind.is_some());
                            if kind.is_some() {
                                host.mirror_after(list, title + k, table + u64::from(k) * 32);
                            }
                        }
                    }
                    None => {
                        // (Read as raw bytes by a shader of renderer port 5
                        // without twins: a null raw view.)
                        if batch && !crate::port_cbv::in_slot() {
                            host.null_copied(index);
                        } else if used.is_some_and(|u| u.kind == ResourceType::Cbv) {
                            host.null_constant(index);
                        } else {
                            host.make_null(index);
                        }
                        if used.is_some() {
                            once!(slot, "a table entry without a view");
                        }
                    }
                }
                clock.lap(Part::Other);
            }
            if crate::tablecosts::places()
                && let Some(index) = heap.index(table)
            {
                crate::tablecosts::table_at(index, heap.slots(), host.count());
            }
            table_count(TableCount::Made, 1);
            crate::viewplace::table_made();
            crate::bindsplit::worked();
            table_count(TableCount::Constants, u64::from(constants));
            table_count(TableCount::Slots, u64::from(n));
            table_count(TableCount::Listed, listed_slots);
            if let Some(began) = census_began {
                census_making += began.elapsed().as_nanos() as u64;
                let (mut views, mut constants, mut unshown) = (RecordHash::default(), Vec::new(), [0u32; 3]);
                for k in 0..n {
                    let handle = table + u64::from(k) * 32;
                    // SAFETY: a descriptor slot in title memory.
                    let words = crate::ownbuf::record_words(handle);
                    if let Some(constant) = crate::descriptor::constant_record(words) {
                        constants.push(constant);
                        views.add([k, u32::MAX, 0]);
                        continue;
                    }
                    views.add(words);
                    let Some(title) = title_first else { continue };
                    match crate::descriptor::view(handle) {
                        Some(view) => {
                            let key = u64::from(words[2]) << 32 | u64::from(words[1]);
                            if !host.shows_record(title + k, key) {
                                unshown[if crate::descriptor::host::is_texture_view(&view) { 0 } else { 1 }] += 1;
                            }
                        }
                        None => unshown[2] += u32::from(!host.shows_none(title + k)),
                    }
                }
                crate::tablecensus::made(crate::tablecensus::Table {
                    list: recording,
                    address: table,
                    slots: n,
                    hash: key.2,
                    views: views.0,
                    constants,
                    in_host: title_first.is_some(),
                    unshown,
                });
            }
            made.push((slot, first * 32));
        }
        if let Some(began) = census {
            crate::tablecensus::took(began.elapsed().as_nanos() as u64, census_making, census_plain);
        }
        made
    }

    /// The first draws, at debug level: what they bind and read
    /// (diagnostics builds).
    #[cfg(feature = "diagnostics")]
    fn trace(&self, kind: &str, count: u32, first: u32) {
        static TRACED: AtomicU64 = AtomicU64::new(0);
        if !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        let listed = crate::capture::listed(crate::queue::presented() + 1);
        let logged = listed || TRACED.fetch_add(1, Ordering::Relaxed) < 64;
        let targets: Vec<String> = self
            .targets
            .iter()
            .filter_map(|&t| crate::resource::host_made(t as This))
            .map(|t| {
                // SAFETY: a live resource.
                let d = unsafe { t.GetDesc() };
                format!("{}x{} f{}", d.Width, d.Height, d.Format.0)
            })
            .collect();
        let v = self.vertex[0];
        let line = format!(
            "{kind} {count} from {first} topology {} pipeline {:#x} targets {targets:?} vb {:#x}+{} stride {} reads {:?}",
            self.topology,
            self.pipeline,
            v.address,
            v.size,
            v.stride,
            self.reads(false)
        );
        if logged {
            tracing::debug!("draw {line}");
        }
        let mut frame = FRAME.lock().unwrap_or_else(|e| e.into_inner());
        if frame.len() < 256 {
            frame.push(line);
        }
    }

    /// What a draw's shaders read, one line per used resource (diagnostics
    /// builds).
    #[cfg(feature = "diagnostics")]
    fn reads(&self, compute: bool) -> Vec<String> {
        let Some(p) = self.host() else {
            return vec!["no host pipeline".into()];
        };
        let mut out = Vec::new();
        for stage in &p.stages {
            let t = stage.translated();
            for u in &t.used {
                let what = match (u.root, self.roots_ref(compute).get(usize::from(u.slot))) {
                    (RootType::Table, Some(Root::Table(table))) => {
                        let handle = table + u64::from(u.table_offset_dwords) * 4;
                        describe(crate::descriptor::view(handle).as_ref())
                    }
                    (root, _) => format!("{root:?}"),
                };
                out.push(format!(
                    "{} {:?} s{}+{}: {what}",
                    stage.shader.hash, u.kind, u.slot, u.table_offset_dwords
                ));
            }
        }
        out
    }

    pub(crate) fn draw(
        &mut self,
        list: &HostList,
        vertices: u32,
        instances: u32,
        first: u32,
        first_instance: u32,
    ) {
        self.window = None;
        #[cfg(feature = "diagnostics")]
        self.trace("draw", vertices, first);
        let ready = self.prepare(list, false);
        // A pipeline with the rectangle geometry stage draws the title's
        // vertices as they are; any other gets its rectangles expanded.
        let rects = self.topology == RECTANGLES && !self.completes_rects();
        let ran = ready && (!rects || self.rectangles(list, vertices, first));
        if rects {
            self.given.vertex_set();
        }
        if ran {
            // Rectangles were expanded into their own vertex buffers.
            let (count, from) = if rects {
                (vertices / 3 * 6, 0)
            } else {
                (vertices, first)
            };
            #[cfg(feature = "diagnostics")]
            list.note_op(|| self.op_text(format!("draw {count}x{instances}"), false));
            // SAFETY: an open list with everything set.
            unsafe {
                list.list
                    .DrawInstanced(count, instances, from, first_instance)
            };
            self.drew(list, self.host());
            DRAWN.fetch_add(1, Ordering::Relaxed);
        }
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }

    /// Whether the bound pipeline completes rectangles itself, in the
    /// geometry stage rectangle pipelines get (`HostPipeline::rects`).
    fn completes_rects(&self) -> bool {
        self.host().is_some_and(|p| p.rects)
    }

    /// Binds vertex buffers holding the rectangles of vertices `first..first
    /// + count` as triangles, made when the list is submitted.
    fn rectangles(&self, list: &HostList, count: u32, first: u32) -> bool {
        let Some(p) = self.host() else {
            return false;
        };
        let rects = u64::from(count / 3);
        for slot in 0..32 {
            let elements: Vec<(u32, u32)> = p
                .inputs
                .iter()
                .filter(|e| e.slot == slot && !e.per_instance)
                .map(|e| (e.offset, e.format))
                .collect();
            if elements.is_empty() {
                continue;
            }
            let v = self.vertex[slot as usize];
            let stride = u64::from(v.stride);
            let from = v.address + u64::from(first) * stride;
            if v.address == 0
                || stride == 0
                || u64::from(first + count) * stride > u64::from(v.size)
                || crate::shadow::find(from, rects * 3 * stride).is_none()
            {
                once!(slot, "rectangle vertices outside their buffer");
                return false;
            }
            let Some((gpu, to)) = list.scratch(rects * 6 * stride) else {
                return false;
            };
            let (from, to, stride) = (from as usize, to as usize, stride as usize);
            let n = rects as usize;
            list.defer_host_read(from, n * 3 * stride, move || {
                // The vertices are read through the kernel, at submission; in
                // place only if that fails, with no change of mapping under
                // the read (see `crate::watch::title_memory_reading`): while
                // the world streams a change is under way most of the time,
                // and this is the thread that submits.
                let mut read = vec![0u8; n * 3 * stride];
                let held = (!crate::host::read_into(from as *const u8, &mut read)).then(crate::watch::title_memory_reading);
                // SAFETY: the vertices lie in a title buffer (checked when
                // recorded) and the scratch memory is the list's.
                let (src, dst) = unsafe {
                    (
                        if held.is_some() { std::slice::from_raw_parts(from as *const u8, n * 3 * stride) } else { &read[..] },
                        std::slice::from_raw_parts_mut(to as *mut u8, n * 6 * stride),
                    )
                };
                crate::primitive::expand_rects(src, dst, stride, &elements);
            });
            let view = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: gpu,
                SizeInBytes: (rects * 6 * stride as u64) as u32,
                StrideInBytes: v.stride,
            };
            // SAFETY: an open list; the view names live scratch memory.
            unsafe { list.list.IASetVertexBuffers(slot, Some(&[view])) };
        }
        true
    }

    pub(crate) fn draw_indexed(
        &mut self,
        list: &HostList,
        indices: u32,
        instances: u32,
        first: u32,
        base: i32,
        first_instance: u32,
    ) {
        self.window = None;
        #[cfg(feature = "diagnostics")]
        self.trace("indexed", indices, first);
        // Indexed rectangles are drawn by the rectangle geometry stage
        // alone (nothing expands them on the CPU).
        let lost = self.topology == RECTANGLES && !self.completes_rects();
        if lost {
            once!("indexed rectangles not drawn");
        }
        let ran = !lost && self.prepare(list, true);
        if ran {
            #[cfg(feature = "diagnostics")]
            list.note_op(|| self.op_text(format!("indexed {indices}x{instances}"), false));
            // SAFETY: an open list with everything set.
            unsafe {
                list.list
                    .DrawIndexedInstanced(indices, instances, first, base, first_instance)
            };
            self.drew(list, self.host());
            DRAWN.fetch_add(1, Ordering::Relaxed);
        }
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }
}

impl State {
    /// Shaders that can write buffers were recorded: arguments may be others
    /// from here on.
    fn buffers_written(&mut self) {
        match &mut self.batch {
            Some(batch) if batches() == 2 => batch.wrote = true,
            batch => *batch = None,
        }
    }

    /// A draw with the pipeline `p` was recorded (as [`State::buffers_written`]
    /// if its shaders can store to buffers).
    fn drew(&mut self, list: &HostList, p: Option<&HostPipeline>) {
        if p.is_none_or(|p| p.stages.iter().any(|stage| stage.translated().stores)) {
            self.batch = None;
        }
        if let Some(p) = p
            && p.stages.iter().any(|s| s.shader.probe.is_some())
        {
            self.light_probe(list, p, false);
        }
    }

    /// A buffer was copied to: what was clamped of it ahead is clamped anew.
    pub(crate) fn copied(&mut self) {
        self.window = None;
        self.batch = None;
    }

    /// The title waits for earlier work (a barrier or a pipeline sync).
    pub(crate) fn synced(&mut self) {
        if self.batch.as_ref().is_some_and(|b| b.wrote) {
            self.batch = None;
        }
    }

    /// Where the clamped record of `kind` at `arguments` of the copy `args`
    /// is, from the open batch or a new one ([`batches`]). `None` if it
    /// cannot be clamped in one.
    fn batched(
        &mut self,
        list: &HostList,
        args: &std::sync::Arc<crate::shadow::Shadow>,
        arguments: u64,
        kind: u32,
    ) -> Option<(ID3D12Resource, u64, bool)> {
        const BATCH_USE: usize = usize::MAX - 0x78;
        const DISPATCH: u32 = 2;
        // Another host list, or this one after its reset ([`windows`]).
        if list.first_use(BATCH_USE) {
            self.batch = None;
        }
        // A draw after dispatches waits for them.
        if kind != DISPATCH {
            self.synced();
        }
        let (id, offset) = (args.id(), args.offset(arguments));
        if let Some(b) = &mut self.batch
            && let Some(at) = b.table.place(id, offset, kind)
        {
            return Some((b.scratch.clone(), at, false));
        }
        self.batch = None;
        let (mut table, scratch) = crate::indirect::open_batch(list, (id, &args.buffer), &argument_copies(args))?;
        self.host_pipeline = 0;
        self.host_roots[1] = 0;
        let at = table.place(id, offset, kind)?;
        self.batch = Some(Batch { table, scratch: scratch.clone(), wrote: false });
        Some((scratch, at, true))
    }

    /// Indirect execution of a one-argument signature of `kind` (PC
    /// numbering: 0 draw, 1 indexed draw, 2 dispatch, 10 mesh dispatch) with
    /// records `stride` bytes apart at title address `arguments`, and the
    /// record count at `count` if the title gives one: the GPU reads them
    /// from the buffer's host copy, where earlier dispatches may have
    /// written them. False if it cannot run on the host.
    pub(crate) fn execute_indirect(
        &mut self,
        list: &HostList,
        (kind, stride, max): (u32, u32, u32),
        arguments: u64,
        count: Option<u64>,
    ) -> bool {
        use crate::indirectcall::{Count, Repeat, Stage};
        // (Taken at once: a call that does not run leaves no execution to repeat.)
        let last = self.indirect_last.take();
        let mut clock = crate::indirectcall::Clock::start();
        // Skip before the argument clamp can mutate the indirect buffer.
        #[cfg(feature = "diagnostics")]
        if crate::pipeline::is_skipped(self.pipeline as This) {
            crate::pipeline::note_drop(self.pipeline as This);
            return false;
        }
        if crate::pipeline::is_builder(self.pipeline as This) && !crate::pipeline::builder_runs() {
            return false;
        }
        const DRAW: u32 = 0;
        const INDEXED: u32 = 1;
        const DISPATCH: u32 = 2;
        const MESH: u32 = 10;
        #[cfg(feature = "diagnostics")]
        let why = |what: &str| crate::pipeline::note_why(format!("indirect kind {kind}: {what}"));
        #[cfg(not(feature = "diagnostics"))]
        let why = |_: &str| {};
        let Some(p) = self.host() else {
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_drop(self.pipeline as This);
            return false;
        };
        // Indirect rectangles (the title's tiled lighting, 256
        // indirect draws a frame, makes their corners from the vertex
        // number) are completed by the pipeline's geometry stage: the
        // arguments stay the title's, three vertices a rectangle. They
        // cannot be expanded on the CPU, which does not know their count.
        // shortcut: in a pipeline without that stage, a rectangle with no
        // per-vertex inputs is drawn as its first triangle (three vertices,
        // half of it), and one with vertex buffers is not drawn.
        let made_rects = !p.rects
            && kind == DRAW
            && self.topology == RECTANGLES
            && !p.inputs.iter().any(|e| !e.per_instance);
        if made_rects {
            once!("indirect rectangles without vertex inputs drawn as their first triangle");
        }
        let matches_kind = match kind {
            DRAW | INDEXED => {
                (self.topology != RECTANGLES || made_rects || p.rects) && !p.compute && !p.mesh
            }
            MESH => !p.compute && p.mesh,
            DISPATCH => p.compute,
            _ => false,
        };
        if !matches_kind {
            why(&format!(
                "pipeline mismatch (compute {}, mesh {}, topology {})",
                p.compute, p.mesh, self.topology
            ));
            return false;
        }
        let len = u64::from(stride) * u64::from(max.max(1));
        let Some(args) = crate::shadow::find_any(arguments, len) else {
            why("arguments outside title buffers");
            return false;
        };
        let counter = match count {
            Some(at) => match crate::shadow::find_any(at, 4) {
                Some(s) => Some((s, at)),
                None => {
                    why("count outside title buffers");
                    return false;
                }
            },
            None => None,
        };
        let Some(signature) = matches!(kind, DRAW | INDEXED | DISPATCH | MESH)
            .then(|| host_signature(kind, stride))
            .flatten()
        else {
            why("no host signature");
            return false;
        };
        if kind == MESH && (mesh_test() == 1 || !mesh_kept(self.pipeline)) {
            why("mesh draws are switched off (VICTORY_MESH_TEST=skip)");
            return false;
        }
        clock.lap(Stage::Checks);
        clock.reached();
        let clamp_span = crate::timeline::span("indirect: the clamp");
        let clamp_own = crate::list::oracle::own(list, "argument clamp", arguments);
        // Splitting a single record with no count buffer preserves its
        // place in the list and does not read a GPU-written count twice.
        let group_base = if kind == DISPATCH && max == 1 && count.is_none() {
            compute_word(p, victory_shader::emit::USER_GROUP_BASE)
        } else {
            None
        };
        let mut second = None;
        // Other single records can still be clamped in a batch.
        let batch = if group_base.is_none() && batches() > 0 && max == 1 && count.is_none() {
            #[cfg(feature = "diagnostics")]
            crate::bufmap::reading(crate::bufmap::Read::Indirect);
            args.refresh(list, arguments, len);
            self.batched(list, &args, arguments, kind).map(|(scratch, at, opened)| {
                clock.count(if opened { Count::BatchOpened } else { Count::BatchPlaced });
                (scratch, at)
            })
        } else {
            None
        };
        if batch.is_some() {
            self.window = None;
        }
        // A window of records clamped in one pass (`windows`): for single
        // records without a count buffer, drawn by shaders that store to no
        // buffer. Anything else ends the window: it uses the scratch buffer
        // or may write the arguments.
        const WINDOW_USE: usize = usize::MAX - 0x77;
        let offset = args.offset(arguments);
        let windowed = windows()
            && kind != DISPATCH
            && max == 1
            && count.is_none()
            && !p.stages.iter().any(|stage| stage.translated().stores);
        // Another host list (a new one after a cut, or this one after its
        // reset) has another scratch buffer, or this one's with old bytes.
        if !windowed || list.first_use(WINDOW_USE) {
            self.window = None;
        }
        let same = |w: &Window| w.copy == args.id() && w.kind == kind && w.stride == stride;
        let hit = self
            .window
            .as_ref()
            .filter(|w| same(w) && offset >= w.base)
            .filter(|w| (offset - w.base) % u64::from(w.step) == 0 && (offset - w.base) / u64::from(w.step) < u64::from(w.records))
            .map(|w| (w.scratch.clone(), offset - w.base));
        if batch.is_none() && hit.is_some() {
            clock.count(Count::WindowHit);
        }
        let (bounded, at) = match batch.or(hit) {
            Some(hit) => hit,
            None => {
                // A record a short step after the last window's last one
                // (the same step as that window's, if it had one): the
                // title walks the buffer, so the ones that step apart
                // after it are clamped with it.
                let (step, records) = match &self.window {
                    Some(w) if windowed && same(w) => {
                        let last = w.base + u64::from(w.records - 1) * u64::from(w.step);
                        let step = offset.saturating_sub(last);
                        let walks = step >= u64::from(stride)
                            && step <= 256
                            && step % 4 == 0
                            && (w.records == 1 || step == u64::from(w.step));
                        if walks {
                            let fit = (args.left(arguments) / step).min(WINDOW_MOST) as u32;
                            (step as u32, (if w.records == 1 { 16 } else { w.records * 2 }).min(fit).max(1))
                        } else {
                            (stride, max)
                        }
                    }
                    _ => (stride, max),
                };
                #[cfg(feature = "diagnostics")]
                crate::bufmap::reading(crate::bufmap::Read::Indirect);
                args.refresh(list, arguments, len.max(u64::from(step) * u64::from(records)));
                if let Some((s, at)) = &counter {
                    #[cfg(feature = "diagnostics")]
                    crate::bufmap::reading(crate::bufmap::Read::Indirect);
                    s.refresh(list, *at, 4);
                }
                // Bounded first: the clamp binds a compute pipeline of its
                // own and copies clamped active records into a scratch
                // buffer at offset 0.
                let count_arg = counter.as_ref().map(|(s, at)| (&s.buffer, s.offset(*at)));
                // More than the record asked for: a window clamped ahead,
                // whose unfilled slots must not spend the list's budget.
                let bounded = if windowed && records > 1 {
                    crate::indirect::bound_ahead(list, (&args.buffer, offset), (kind, step, records))
                } else if let Some(base) = group_base {
                    // The groups past 65,535 in x run as second records,
                    // `records` records on in the scratch buffer.
                    second = Some((base, u64::from(step) * u64::from(records)));
                    crate::indirect::bound_split(list, (&args.buffer, offset), count_arg, (kind, step, records))
                } else {
                    crate::indirect::bound(list, (&args.buffer, offset), count_arg, (kind, step, records))
                };
                let Some(bounded) = bounded else {
                    self.window = None;
                    why("not bounded (no clamp, or arguments not 4-byte aligned)");
                    return false;
                };
                clock.count(Count::Bounded);
                self.host_pipeline = 0;
                self.host_roots[1] = 0;
                self.window = windowed.then(|| Window {
                    copy: args.id(),
                    kind,
                    stride,
                    step,
                    base: offset,
                    records,
                    scratch: bounded.clone(),
                });
                (bounded, 0)
            }
        };
        drop(clamp_own);
        drop(clamp_span);
        clock.lap(Stage::Clamp);
        // The repeat (`crate::indirectcall`): right after an execution of the
        // same pipeline, nothing recorded between, the host list as that one
        // left it.
        let adjacent = crate::list::thin::follows_indirect();
        let key = crate::indirectcall::Key {
            list: std::ptr::from_ref(list) as usize,
            pipeline: self.pipeline,
            pso: p.pso.as_raw() as usize,
            kind,
        };
        let repeat = crate::indirectcall::decide(
            adjacent && crate::indirectcall::repeat(),
            adjacent,
            last,
            key,
            kind != DISPATCH && repeats_plainly(p, self.pipeline),
            self.host_pipeline == key.pso && self.host_roots[0] == p.root.as_raw() as usize,
        );
        clock.decided(repeat, adjacent);
        let bind_span = crate::timeline::span("indirect: the bind");
        let indirect = crate::bindsplit::indirect();
        let ran = repeat == Repeat::Yes
            || match kind {
                DRAW | INDEXED => self.prepare(list, kind == INDEXED),
                MESH => self.prepare_for(list, false, true),
                DISPATCH => self.bind(list, p, true),
                _ => false,
            };
        drop(indirect);
        drop(bind_span);
        clock.lap(Stage::Bind);
        if !ran {
            why("prepare failed");
            return false;
        }
        #[cfg(feature = "diagnostics")]
        list.note_op(|| {
            self.op_text(format!("indirect kind {kind} max {max} at {arguments:#x}"), kind == DISPATCH)
        });
        #[cfg(feature = "diagnostics")]
        list.ran_indirect(p.pso.as_raw() as usize, &p.name, kind, max, &self.user);
        if kind == MESH {
            self.mesh_scissor(list, true);
        }
        clock.lap(Stage::After);
        let execute_span = crate::timeline::span("indirect: the host's ExecuteIndirect");
        let name_args = |at: u64| {
            use windows::core::Interface;
            crate::list::oracle::name_at(list, bounded.as_raw() as u64, at, arguments, "indirect arguments");
            if let (Some((s, c)), Some(title)) = (counter.as_ref(), count) {
                crate::list::oracle::name_at(list, s.buffer.as_raw() as u64, s.offset(*c), title, "an indirect count");
            }
        };
        name_args(at);
        // SAFETY: an open list with everything set; the scratch buffer and
        // host copies are kept alive by the list, and the signature is cached.
        unsafe {
            list.list.ExecuteIndirect(
                &signature,
                max,
                &bounded,
                at,
                counter.as_ref().map(|(s, _)| &s.buffer),
                counter.as_ref().map_or(0, |(s, at)| s.offset(*at)),
            )
        };
        // The groups past 65,535 in x: the second records, with the first
        // group in x at 65,535 (a dispatch runs at most 65,535 groups in
        // each dimension). Records that asked for fewer run no groups here.
        if let Some(((param, dword), offset)) = second {
            // SAFETY: as above; the compute root signature bound has the
            // user-data parameter `param` with dword `dword`.
            unsafe {
                list.list.SetComputeRoot32BitConstant(param, 65535, dword);
                name_args(at + offset);
                list.list.ExecuteIndirect(
                    &signature,
                    max,
                    &bounded,
                    at + offset,
                    counter.as_ref().map(|(s, _)| &s.buffer),
                    counter.as_ref().map_or(0, |(s, at)| s.offset(*at)),
                );
                list.list.SetComputeRoot32BitConstant(param, 0, dword);
            }
        }
        drop(execute_span);
        clock.lap(Stage::Execute);
        if kind == MESH {
            self.mesh_scissor(list, false);
        }
        if kind == DISPATCH {
            self.buffers_written();
        } else {
            self.drew(list, Some(p));
        }
        // The scratch buffer stays readable as arguments: the next draw of
        // the window reads it with no barrier, and the next clamp moves it
        // back (`crate::indirect`).
        if kind == DISPATCH {
            DISPATCHED.fetch_add(1, Ordering::Relaxed);
        } else {
            DRAWN.fetch_add(1, Ordering::Relaxed);
        }
        self.indirect_last = Some(key);
        clock.lap(Stage::After);
        clock.ran();
        true
    }
}

/// Whether nothing of `p`'s bind is per execution, so that an indirect
/// execution right after another of it needs no bind of its own
/// (`crate::indirectcall`): no stage stores to buffers (what is stored is
/// noted per bind for its write-back) or writes through a root view, none
/// reads title memory by address (its directory and faults are made ready
/// per bind), not the structure builder's, no light probe or stand-in for
/// the indirect light (their tables are kept per bind).
fn repeats_plainly(p: &HostPipeline, pipeline: usize) -> bool {
    !crate::pipeline::is_builder(pipeline as This)
        && p.stages.iter().all(|stage| {
            let t = stage.translated();
            !t.stores
                && stage.root_uavs.is_empty()
                && !t.host.root_srvs.contains(&victory_shader::emit::SLOT_MEMORY)
                && stage.shader.probe.is_none()
                && stage.shader.ambient.is_none()
        })
}

/// `DispatchX`: the counts are threads (the console's dispatch initiator bit
/// "use thread dimensions"; DexNom/VIctory bc3cd4b0). Taken for groups, a
/// rehydration stage of the structure builder ran up to 64 times its threads
/// and stored over the structures after its own (runs light-1 to light-9).
const THREAD_DIMENSIONS: u32 = 0x20;

/// `VICTORY_THREAD_DIMENSIONS=0`: such counts are taken for groups, as before.
fn thread_dimensions() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_THREAD_DIMENSIONS").is_none_or(|v| v != "0"))
}

/// The groups of `size` threads that hold `threads`.
fn dispatch_groups(threads: [u32; 3], size: [u32; 3]) -> [u32; 3] {
    std::array::from_fn(|i| threads[i].div_ceil(size[i]))
}

/// Where a compute pipeline's user data has a word the host computes: the
/// root parameter and the dword in it.
fn compute_word(p: &HostPipeline, kind: u32) -> Option<(u32, u32)> {
    let stage = p.stages.first().filter(|_| p.compute)?;
    let (param, _) = stage.user_data?;
    let word = stage.translated().host.user_data.iter().find(|u| u.root == RootType::Other(kind))?;
    Some((param, word.index))
}

#[cfg(test)]
mod thread_tests {
    use super::*;

    #[test]
    fn threads_are_counted_in_the_programs_groups() {
        assert_eq!(dispatch_groups([8847, 1, 1], [64, 1, 1]), [139, 1, 1]);
        assert_eq!(dispatch_groups([74, 1, 1], [64, 1, 1]), [2, 1, 1]);
        assert_eq!(dispatch_groups([32, 1, 1], [32, 1, 1]), [1, 1, 1]);
        assert_eq!(dispatch_groups([0, 12, 9], [64, 4, 4]), [0, 3, 3]);
    }
}

/// The host command signature for one argument of `kind` with records
/// `stride` bytes apart (no root arguments, so no root signature), made
/// once.
fn host_signature(kind: u32, stride: u32) -> Option<ID3D12CommandSignature> {
    static MADE: std::sync::Mutex<Vec<((u32, u32), ID3D12CommandSignature)>> =
        std::sync::Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, s)) = made.iter().find(|(k, _)| *k == (kind, stride)) {
        return Some(s.clone());
    }
    let argument = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE(kind as i32),
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: 1,
        pArgumentDescs: &argument,
        NodeMask: 0,
    };
    let mut signature: Option<ID3D12CommandSignature> = None;
    // SAFETY: a description of one argument; no root arguments.
    let result = unsafe {
        crate::host::host()?.device.CreateCommandSignature(
            &desc,
            None::<&ID3D12RootSignature>,
            &mut signature,
        )
    };
    if let Err(e) = result {
        once!(error = %e, kind, stride, "host command signature refused");
        return None;
    }
    let signature = signature?;
    made.push(((kind, stride), signature.clone()));
    Some(signature)
}

/// Gets what a shader reads or writes through a view ready: buffer data
/// copied, textures moved to the state they need.
pub(crate) fn view_kind(view: &View) -> Option<ResourceType> {
    match view {
        View::Shader(..) | View::Placed(false, ..) => Some(ResourceType::Srv),
        View::Unordered(..) | View::Placed(true, ..) => Some(ResourceType::Uav),
        _ => None,
    }
}

/// The host state a depth view needs of its texture: the read state if the
/// view writes no plane the format has (the title's read-only flags), else
/// the write state.
/// shortcut: whole textures have one state, so a view that writes one of
/// two planes counts as writing.
fn depth_state(texture: &ID3D12Resource, desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>) -> u32 {
    // D16_UNORM and D32_FLOAT: depth formats without a stencil plane.
    const ONE_PLANE: [i32; 2] = [55, 40];
    let Some(desc) = desc else {
        return DEPTH_WRITE;
    };
    let format = if desc.Format.0 == 0 {
        // SAFETY: a live texture; a view without a format has its own.
        unsafe { texture.GetDesc() }.Format.0
    } else {
        desc.Format.0
    };
    let mut needed = D3D12_DSV_FLAG_READ_ONLY_DEPTH.0;
    if !ONE_PLANE.contains(&format) {
        needed |= D3D12_DSV_FLAG_READ_ONLY_STENCIL.0;
    }
    if desc.Flags.0 & needed == needed {
        DEPTH_READ
    } else {
        DEPTH_WRITE
    }
}

/// A few things, up to `N` of them without memory of the heap: what a draw's
/// tables are gone through with, some six lists a stage.
pub(crate) struct Few<T, const N: usize> {
    few: [T; N],
    len: usize,
    /// All of them, if they are more.
    many: Vec<T>,
}

impl<T: Copy + Default, const N: usize> Default for Few<T, N> {
    fn default() -> Self {
        Few { few: [T::default(); N], len: 0, many: Vec::new() }
    }
}

impl<T: Copy, const N: usize> Few<T, N> {
    fn push(&mut self, what: T) {
        if self.many.is_empty() && self.len < N {
            self.few[self.len] = what;
            self.len += 1;
        } else {
            if self.many.is_empty() {
                self.many.extend_from_slice(&self.few);
            }
            self.many.push(what);
        }
    }
}

impl<T, const N: usize> std::ops::Deref for Few<T, N> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        if self.many.is_empty() { &self.few[..self.len] } else { &self.many }
    }
}

impl<T, const N: usize> std::ops::DerefMut for Few<T, N> {
    fn deref_mut(&mut self) -> &mut [T] {
        if self.many.is_empty() { &mut self.few[..self.len] } else { &mut self.many }
    }
}

/// What [`State::tables`] and the one-view root tables count for
/// [`table_line`].
#[derive(Clone, Copy)]
enum TableCount {
    /// Tables made afresh that draws asked for.
    Asked,
    /// Of them, the list's own made before (`fresh_tables`).
    Again,
    /// Made in dynamic slots.
    Made,
    /// Of those, holding a constant buffer (whose bytes are the list's own,
    /// copied at its submission: such a table cannot serve another list).
    Constants,
    /// Their slots.
    Slots,
    /// Of those, copied from the views the list made before
    /// (`HostHeap::make_listed`).
    Listed,
    /// Root SRVs and UAVs bound as one-view tables, and those made.
    RootAsked,
    RootMade,
    /// Tables read where the title has them ([`tables_in_place`]) instead of
    /// made, and the constant buffer views made in the title's slots for them.
    InPlace,
    InPlaceConstants,
    /// Tables not taken in place and made afresh after all: a view the
    /// title's own slot does not show (held back, or it cannot); a constant
    /// buffer's slot another list has; anything else (too many slots or
    /// constant buffers, a constant buffer kept another way).
    Unshown,
    Claimed,
    NotInPlace,
    /// Tables of the title's own slots a draw read ([`own_tables_once`]),
    /// and those of them left as they were.
    OwnAsked,
    OwnAgain,
    /// Tables made in one go (`crate::descriptor::host::table_batch`).
    Batched,
}

const TABLE_COUNTS: usize = 16;

/// [`TableCount`] since the last frame line, added from each thread's own
/// every 4,096 tables (as `shadow::quick_count`).
static TABLE_COUNTED: [AtomicU64; TABLE_COUNTS] = [const { AtomicU64::new(0) }; TABLE_COUNTS];

thread_local! {
    static TABLE_COUNTING: std::cell::Cell<[u64; TABLE_COUNTS]> = const { std::cell::Cell::new([0; TABLE_COUNTS]) };
}

fn table_count(what: TableCount, n: u64) {
    // (The port's conditions, `crate::portline`: every count, exact.)
    let fig = match what {
        TableCount::Asked => Some(crate::portline::Fig::FreshAsked),
        TableCount::Again => Some(crate::portline::Fig::FreshAgain),
        TableCount::Made => Some(crate::portline::Fig::TablesMade),
        TableCount::Slots => Some(crate::portline::Fig::TableSlots),
        TableCount::RootMade => Some(crate::portline::Fig::RootTablesMade),
        TableCount::OwnAsked => Some(crate::portline::Fig::OwnTablesRead),
        _ => None,
    };
    if let Some(fig) = fig {
        crate::portline::add(fig, n);
    }
    TABLE_COUNTING.with(|c| {
        let mut counts = c.get();
        counts[what as usize] += n;
        if counts[TableCount::Asked as usize] + counts[TableCount::RootAsked as usize] >= 4096 {
            for (total, n) in TABLE_COUNTED.iter().zip(counts) {
                total.fetch_add(n, Ordering::Relaxed);
            }
            counts = [0; TABLE_COUNTS];
        }
        c.set(counts);
    });
}

/// With the frame line: descriptor tables per frame over `frames`. Nothing
/// while there are none.
pub(crate) fn table_line(frames: f64) {
    crate::rootcb::line(frames);
    let c = TABLE_COUNTED.each_ref().map(|t| t.swap(0, Ordering::Relaxed) as f64 / frames);
    let at = |what: TableCount| c[what as usize];
    if at(TableCount::Asked) + at(TableCount::RootAsked) == 0.0 {
        return;
    }
    tracing::info!(
        "descriptor tables per frame: {:.0} tables made afresh asked by draws, {:.0} of them the list's own again, {:.0} made ({:.0} holding a constant buffer) with {:.0} slots, {:.0} of those copied from views the list made before; {:.0} root views bound as tables, {:.0} made",
        at(TableCount::Asked),
        at(TableCount::Again),
        at(TableCount::Made),
        at(TableCount::Constants),
        at(TableCount::Slots),
        at(TableCount::Listed),
        at(TableCount::RootAsked),
        at(TableCount::RootMade),
    );
    if at(TableCount::InPlace) + at(TableCount::Unshown) + at(TableCount::Claimed) + at(TableCount::NotInPlace) > 0.0 {
        tracing::info!(
            "descriptor tables read where the title has them per frame (VICTORY_TABLES_IN_PLACE=1): {:.0} found in the title's own slots \
             instead of made, {:.0} constant buffer views made in those slots; made afresh after all: {:.0} with a view its own slot does \
             not show, {:.0} with a constant buffer slot another list has, {:.0} others; {:.1} slots a list had for itself were \
             found written again before it let go",
            at(TableCount::InPlace),
            at(TableCount::InPlaceConstants),
            at(TableCount::Unshown),
            at(TableCount::Claimed),
            at(TableCount::NotInPlace),
            crate::descriptor::host::CLAIMED_WRITTEN.swap(0, Ordering::Relaxed) as f64 / frames,
        );
    }
    {
        use crate::descriptor::host::{FRAME_VIEWS, KEPT_SAME, frame_views, keep_same, table_batch};
        let [made, kept] = FRAME_VIEWS.each_ref().map(|n| n.swap(0, Ordering::Relaxed) as f64 / frames);
        let same = KEPT_SAME.swap(0, Ordering::Relaxed) as f64 / frames;
        let batched = at(TableCount::Batched);
        if frame_views() || keep_same() || table_batch() || kept + same + batched > 0.0 {
            tracing::info!(
                "views of lists' tables per frame: {made:.0} made, {kept:.0} kept from an earlier list of the frame (VICTORY_FRAME_VIEWS=1: now {}); \
                 {same:.0} slots already held their view's resource (VICTORY_KEEP_SAME=1: now {}); {batched:.0} tables made in one go \
                 (VICTORY_TABLE_BATCH=1: now {})",
                if frame_views() { "on" } else { "off" },
                if keep_same() { "on" } else { "off" },
                if table_batch() { "on" } else { "off" },
            );
        }
    }
    crate::tablecosts::line(frames);
    crate::indirectcall::line(frames);
    crate::bindsplit::line(frames);
    crate::viewstore::line(frames);
    crate::viewplace::line(frames);
    crate::tablefill::line(frames);
    crate::tablesfill::line(frames);
    crate::notfilled::line(frames);
    crate::tablesrest::line(frames);
    crate::tablemoves::line(frames);
    crate::bindholders::line(frames);
    #[cfg(feature = "diagnostics")]
    crate::descriptor::views_line(frames);
    crate::tablereads::line(frames);
    crate::drawcensus::line(frames);
    crate::tablecosts::places_line(frames);
    crate::listcost::line(frames);
    crate::samestate::line(frames);
    crate::rootlayout::line(frames);
    #[cfg(feature = "diagnostics")]
    heap_census_line(frames);
    #[cfg(feature = "diagnostics")]
    tex_census_line(frames);
    crate::moved::line(frames);
    if at(TableCount::OwnAsked) > 0.0 {
        tracing::info!(
            "tables of the title's own slots per frame (VICTORY_OWN_TABLES_ONCE=1): {:.0} read by draws, {:.0} of them left as they \
             were (read before by the list, nothing changed in it since, every slot showing its record; VICTORY_OWN_BUFFERS_ONCE now {})",
            at(TableCount::OwnAsked),
            at(TableCount::OwnAgain),
            if crate::listcost::buffer_tables_on() { "on" } else { "off" },
        );
    }
    crate::tablecensus::line();
}

/// A table made afresh in dynamic slots, in a list ([`State::tables`]).
struct FreshTable {
    first: u32,
    /// The list's epoch ([`HostList::epoch`]) at which all its entries that
    /// these readers (a stage's list of what it reads, whether it stores, the
    /// tested depth target) read were brought up to date, and whether that read the
    /// tested depth target.
    epoch: u64,
    ready: Vec<((usize, usize, bool, usize), bool)>,
}

/// Whether a table of the title's own slots (one without a constant buffer:
/// `State::table_entry`) that a list reads again is left as it is, as a table
/// made afresh is ([`ready_once`]): `VICTORY_OWN_TABLES_ONCE=1`; off by
/// default; with `VICTORY_AB` on and off while the title runs.
///
/// Every draw went through every entry of every such table: the title's
/// record looked up, its view fetched, its buffer's host copy found and its
/// refresh asked for again, its texture's state asked for again. A pass binds
/// the same tables for all its draws. Left as it is when: the list read the
/// same records at the same table for the same reader (stage, whether it
/// stores, the depth target tested) at its present epoch, the shader writes
/// through none of them, and the title's own host slot of every entry still
/// shows the entry's record (a slot a pass made null or holds back is gone
/// through again, as before).
fn own_tables_once() -> bool {
    crate::opted!("VICTORY_OWN_TABLES_ONCE")
}

/// Whether the buffer views' slots of a table of the title's own slots that
/// a draw goes through are made together (`HostHeap::mirror_buffers`), not
/// one by one as `table_entry` reaches them: `VICTORY_OWN_SLOTS_BATCH=1`; off
/// by default; with `VICTORY_AB` on and off while the title runs.
fn own_slots_batch() -> bool {
    crate::opted!("VICTORY_OWN_SLOTS_BATCH")
}

/// A stage's reader of a table: its list of what it reads (address, entries),
/// whether it stores, the depth target tested.
type Reader = (usize, usize, bool, usize);

/// What a list knows of the tables of the title's own slots it read: by
/// (table, the group of entries read, hash of their records), the list's epoch
/// at which they were brought up to date and for which readers, each with
/// whether it read a view of the tested depth target; and what keeps them at
/// a later epoch (`crate::moved`).
#[derive(Default)]
struct OwnTables(std::collections::HashMap<(u64, usize, u64), OwnNote, std::hash::BuildHasherDefault<crate::host::AddressHash>>);

#[derive(Default)]
struct OwnNote {
    /// (Kept by the moves at a later epoch: stamped with that one.)
    at: std::cell::Cell<u64>,
    readers: Vec<(Reader, bool)>,
    /// The textures of its views (`crate::moved`).
    deps: crate::moved::TableDeps,
    /// The list's life, its writes of title memory and the card-only count
    /// at `at` (`crate::listcost::Now`).
    life: u64,
    writes: u64,
    cards: u64,
}

/// What [`OwnTables::ready`] finds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OwnReady {
    /// Brought up to date by the reader at this epoch; whether it read the
    /// tested depth target.
    Ready(bool),
    /// At an earlier epoch, and nothing it depends on moved since.
    Kept(bool),
    /// At an earlier epoch, and not kept.
    Moved,
    /// Not by this reader.
    No,
}

impl OwnTables {
    /// Whether `reader` had the table brought up to date with nothing changed
    /// since that it depends on (`unmoved(life, at, textures)`: whether none
    /// of `textures` moved in the list since epoch `at` of its life `life`).
    fn ready(&self, key: &(u64, usize, u64), now: &crate::listcost::Now, reader: Reader, unmoved: impl FnOnce(u64, u64, &[usize]) -> bool) -> OwnReady {
        let Some(note) = self.0.get(key) else {
            return OwnReady::No;
        };
        let Some(depth) = note.readers.iter().find(|(r, _)| *r == reader).map(|&(_, depth)| depth) else {
            return OwnReady::No;
        };
        if note.at.get() == now.epoch {
            return OwnReady::Ready(depth);
        }
        if now.moved
            && !note.deps.bound()
            && (note.writes, note.cards) == (now.writes, now.cards)
            && unmoved(note.life, note.at.get(), note.deps.keys())
        {
            // (What held at its epoch holds at this one.)
            note.at.set(now.epoch);
            return OwnReady::Kept(depth);
        }
        OwnReady::Moved
    }

    /// `reader` brought the table up to date, its views depending on the
    /// textures `deps`; `now` is the list as it is after that.
    fn note(&mut self, key: (u64, usize, u64), now: &crate::listcost::Now, reader: Reader, depth: bool, deps: crate::moved::TableDeps) {
        let note = self.0.entry(key).or_default();
        if note.at.get() != now.epoch || note.readers.is_empty() {
            *note = OwnNote { at: std::cell::Cell::new(now.epoch), readers: Vec::new(), deps, life: now.life, writes: now.writes, cards: now.cards };
        } else {
            note.deps.join(&deps);
        }
        if note.readers.len() < 16 && !note.readers.iter().any(|(r, _)| *r == reader) {
            note.readers.push((reader, depth));
        }
    }
}

/// Whether a table that holds a constant buffer is read where the title has
/// it, in the title's own slots of the host heap, instead of being made
/// afresh in dynamic slots for the draw (`VICTORY_TABLES_IN_PLACE=1`; off by
/// default; with `VICTORY_AB` on and off while the title runs).
///
/// Translated shaders read a table at its offset in the heap, and each of its
/// descriptors at a fixed place from there: a table's constant buffer cannot
/// be bound apart from its views without another translation. But the views
/// do not change with the draw; what changes is the constant buffer, and the
/// table was made afresh only because that one's bytes are copied for the
/// list (the host wants them on 256 bytes). So here the title's slots are the
/// table: its views as the title's slots show them, each made once when the
/// title writes it or a draw first reads it, and the constant buffer view
/// made in the title's own slot, of the list's copy as before. That slot is
/// then this list's until it has run ([`State::table_in_place`]).
///
/// What it leans on: the title leaves a table as it is until the list that
/// reads it has run, which the console asks of it too (its card reads the
/// table when the list runs), and which lists written down and translated
/// later already lean on (`crate::list::thin`).
fn tables_in_place() -> bool {
    crate::opted!("VICTORY_TABLES_IN_PLACE")
}

/// The most slots of a table read in place, and the most constant buffers in
/// it: larger ones are made afresh as before.
const IN_PLACE_SLOTS: u32 = 64;
const IN_PLACE_CONSTANTS: usize = 4;

/// What a list remembers of a record its draws read as a shader resource
/// through a table in place: the list's epoch ([`HostList::epoch`]) at which
/// what the record shows was made readable, the depth target tested then,
/// whether the view is that target's, and whether it is a texture's.
type ReadyViews = std::collections::HashMap<[u32; 3], (u64, usize, bool, bool), std::hash::BuildHasherDefault<crate::host::AddressHash>>;

/// [`readable`] of the view recorded at `handle`, read as `kind`: whether it
/// is a texture's view; `None` without a view. A shader resource the list
/// made readable before, with nothing changed in the list since and the same
/// depth target tested, is not gone through again: what
/// `HostHeap::make_listed` remembers of the views of a table made afresh
/// (`Listed::ready`), here for a table read in place.
fn readable_once(ready: &mut ReadyViews, list: &HostList, kind: ResourceType, handle: u64) -> Option<bool> {
    let words = crate::descriptor::record_at(handle)?;
    let tested = TESTED_DEPTH.get();
    let resource = kind == ResourceType::Srv;
    if resource
        && let Some(&(epoch, target, depth, texture)) = ready.get(&words)
        && epoch == list.epoch()
        && target == tested.0
    {
        if depth {
            TESTED_DEPTH.set((tested.0, true));
        }
        return Some(texture);
    }
    let view = crate::descriptor::view(handle)?;
    let texture = crate::descriptor::host::is_texture_view(&view);
    TESTED_DEPTH.set((tested.0, false));
    readable(list, kind, &view);
    let depth = TESTED_DEPTH.get().1;
    TESTED_DEPTH.set((tested.0, tested.1 || depth));
    if resource {
        // (The epoch as it is now: what this changed itself it need not do
        // again.)
        ready.insert(words, (list.epoch(), tested.0, depth, texture));
    }
    Some(texture)
}

/// What `list` is at now, as far as what a view a draw reads needs goes
/// (`crate::listcost`).
fn known_now(list: &HostList) -> crate::listcost::Now {
    crate::listcost::Now {
        epoch: list.epoch(),
        writes: list.writes(),
        cards: crate::cardonly::promotions(),
        tested: TESTED_DEPTH.get().0,
        textures: crate::listcost::textures_on(),
        moved: crate::moved::used(),
        life: list.life(),
    }
}

/// Whether the view the record `words` names, read as `kind` by the shader
/// being bound, needs nothing done ([`readable`] of it changes nothing,
/// `crate::listcost`): then whether it is a texture's view (as
/// `crate::descriptor::host::is_texture_view` says). A view of the tested
/// depth target marks it read, as [`readable`] does.
///
/// With it, the textures its readiness depends on (`crate::moved`). `view`:
/// the view, for the census of `crate::moved`.
fn known_ready(
    known: &crate::listcost::Known,
    list: &HostList,
    kind: ResourceType,
    words: [u32; 3],
    view: impl FnOnce() -> Option<View>,
) -> Option<(bool, crate::moved::Deps)> {
    let now = known_now(list);
    let held = known.ready(crate::listcost::key_of(words), crate::listcost::use_code(kind, STORES.get()), &now, |life, at, keys| {
        list.unmoved(life, at, keys)
    })?;
    if held.by_moves {
        crate::moved::count(crate::moved::Count::ViewsKept, 1);
        #[cfg(feature = "diagnostics")]
        if crate::moved::census()
            && let Some(view) = view()
        {
            let tested = TESTED_DEPTH.get();
            let before = list.census_state();
            readable(list, kind, &view);
            TESTED_DEPTH.set(tested);
            let changed = list.census_state() != before;
            crate::moved::count(crate::moved::Count::CensusViews, 1);
            crate::moved::count(crate::moved::Count::CensusViewsChanged, u64::from(changed));
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = view;
    if held.depth {
        TESTED_DEPTH.set((now.tested, true));
    }
    crate::listcost::count(held.texture, true);
    Some((held.texture, held.deps))
}

/// Of what [`readable`] says `view` depends on, what a mark keeps: none for
/// a view of the buffer class (`crate::listcost::Class`).
fn class_deps(view: &View, deps: crate::moved::Deps) -> crate::moved::Deps {
    if texture_class(view) { deps } else { crate::moved::Deps::NONE }
}

/// Whether what [`readable`] does for `view` depends on the list's epoch: a
/// texture's view, those the title placed among them, and unordered access
/// to a texture (`crate::listcost::Class`).
fn texture_class(view: &View) -> bool {
    crate::descriptor::host::is_texture_view(view)
        || matches!(view, View::Unordered(r, _, _) if crate::resource::buffer_bytes(*r as This).is_none())
}

/// [`readable`] of `view` (named by the record `words`) read as `kind`, and
/// noted as gone through ([`note_known`]).
/// What the view depends on, as a mark keeps it ([`class_deps`]).
fn readable_noted(known: &mut crate::listcost::Known, list: &HostList, kind: ResourceType, words: [u32; 3], view: &View) -> crate::moved::Deps {
    let tested = TESTED_DEPTH.get();
    TESTED_DEPTH.set((tested.0, false));
    let deps = readable(list, kind, view);
    let depth = TESTED_DEPTH.get().1;
    TESTED_DEPTH.set((tested.0, tested.1 || depth));
    note_known(known, list, kind, words, view, depth, deps);
    class_deps(view, deps)
}

/// `view` (named by the record `words`) was gone through as `kind`
/// ([`readable`]), and was a view of the tested depth target (`depth`).
/// What it needs again depends on what it is: textures, those the title
/// placed among them, by the list's epoch; everything else (buffers,
/// constant buffers, samplers) by the list's writes of title memory.
fn note_known(
    known: &mut crate::listcost::Known,
    list: &HostList,
    kind: ResourceType,
    words: [u32; 3],
    view: &View,
    depth: bool,
    deps: crate::moved::Deps,
) {
    use crate::listcost::Class;
    let texture = crate::descriptor::host::is_texture_view(view);
    let class = if texture_class(view) { Class::Texture } else { Class::Buffer };
    crate::listcost::count(class == Class::Texture, false);
    let code = crate::listcost::use_code(kind, STORES.get());
    known.note(crate::listcost::key_of(words), code, class, &known_now(list), depth, texture, class_deps(view, deps));
}

/// For the census: whether title slot `index`, made from the record at
/// `handle`, shows another host copy than a making now would find: of a
/// buffer view (`Some(true)`) or of a texture view (`Some(false)`; a view
/// cast over another texture counts too); `None`: the same, or not known.
#[cfg(feature = "diagnostics")]
fn shown_elsewhere(host: &crate::descriptor::host::HostHeap, index: u32, handle: u64) -> Option<bool> {
    let view = crate::descriptor::view(handle)?;
    if let Some((shadow, ..)) = crate::descriptor::host::buffer_copy(&view) {
        return (host.shows(index, &shadow.buffer) == Some(false)).then_some(true);
    }
    let view = crate::descriptor::host::placed_texture(&view).unwrap_or(view);
    let View::Shader(resource, _) = view else {
        return None;
    };
    let texture = crate::resource::host_resource(resource as This)?;
    (host.shows(index, texture) == Some(false)).then_some(false)
}

/// A number for a recording that makes tables ([`State::recording`]).
fn next_recording() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The name a list takes the title's slots by ([`State::in_place`]): its
/// recording's number, never 0.
fn claimer(recording: u64) -> u32 {
    (recording as u32).max(1)
}

/// Whether a table a list reads again, with nothing changed in the list
/// since, is left as it is (`VICTORY_READY_ONCE=0`: every entry is gone
/// through again at every draw).
fn ready_once() -> bool {
    crate::toggled!("VICTORY_READY_ONCE")
}

/// Told apart from [`RecordHash`]es: the key of a table made afresh known
/// by the title's fill's note (`crate::tablefill`).
const FILL_KEY: u64 = 0x5f1e_7ab1_e000_0001;

/// A hash of records' words: 64 bits, two multiplications a record. (The
/// standard library's took 3 % of the recording threads' time.)
#[derive(Default)]
struct RecordHash(u64);

impl RecordHash {
    fn add(&mut self, [a, b, c]: [u32; 3]) {
        let fold = |x: u64, y: u64| {
            let p = u128::from(x) * u128::from(y);
            p as u64 ^ (p >> 64) as u64
        };
        let words = u64::from(a) << 32 | u64::from(b);
        let first = fold(self.0 ^ words ^ 0x2d35_8dcc_aa6c_78a5, 0x8bb8_4b93_962e_acc9 ^ u64::from(c));
        self.0 = fold(first ^ 0x4b33_a62e_d433_d4a3, 0x4d5a_2da5_1de1_aa47 ^ self.0.rotate_left(23)) ^ first;
    }
}

///
/// Returns the textures (host copies, as the list's states key them) what it
/// did depends on (`crate::moved`): of a texture read as a shader resource,
/// the texture and a cast's source; `BOUND` where that is not known (a view
/// placed over another texture, unordered access); for a buffer's view the
/// caller takes none ([`class_deps`]).
fn readable(list: &HostList, kind: ResourceType, view: &View) -> crate::moved::Deps {
    const UNORDERED_ACCESS: u32 = 0x8;
    let mut deps = crate::moved::Deps::NONE;
    let placed = crate::descriptor::host::placed_texture(view);
    let view = placed.as_ref().unwrap_or(view);
    // Buffer views read title memory: their range is copied at submission;
    // what shaders write through unordered access goes back to it after.
    if let Some((shadow, address, len)) = crate::descriptor::host::buffer_copy_after_making(view) {
        #[cfg(feature = "diagnostics")]
        crate::bufmap::reading(crate::bufmap::Read::View);
        shadow.refresh(list, address, len);
        if kind == ResourceType::Uav {
            // A shader that cannot store to buffers leaves the range as
            // the title has it: nothing to find afterwards.
            if STORES.get() || !write_skip() {
                #[cfg(feature = "diagnostics")]
                crate::host::wide_write(address, len, 0);
                shadow.gpu_writes(list, address, len);
            } else {
                #[cfg(feature = "diagnostics")]
                {
                    crate::copystat::add(crate::copystat::C::GpuWritesLeftOut, 1);
                    crate::copystat::add(crate::copystat::C::GpuWritesLeftOutBytes, len);
                }
            }
        }
    }
    match (view, kind) {
        (View::Shader(resource, _), ResourceType::Srv) => {
            // A view the title placed, in another format, in the memory of
            // a texture the host writes: that texture's texels, copied on
            // the host (title memory does not have them).
            // Where every descriptor of the view shows that texture itself
            // (`crate::resource::read_cast`), it is read as it is: no copy.
            let cast = crate::resource::read_cast(*resource as This);
            let mut source_key = 0;
            if let Some(source) = cast {
                source_key = crate::list::ensure_state_keyed(list, source, SHADER_RESOURCE);
                #[cfg(feature = "diagnostics")]
                crate::copystat::add(crate::copystat::C::AliasCast, 1);
            }
            let alias = if cast.is_none() { crate::resource::alias_of(*resource as This) } else { None };
            let aliased = cast.is_some() || alias.is_some_and(|source| crate::texture::alias(list, *resource as This, source));
            if !aliased
                && let Some(t) = crate::resource::host_copy(*resource as This)
                && t.flags() & 0x7 == 0
            {
                // (A texture the title writes: no target, depth or unordered
                // access, `crate::texture::title_written`.)
                // Of a texture the title placed, the levels the view shows.
                let first = match (&placed, view) {
                    (Some(_), View::Shader(_, Some(desc))) => crate::resource::first_mip(desc),
                    _ => 0,
                };
                crate::texture::upload_from(list, *resource as This, first);
            }
            // A depth texture shaders also write: what they wrote, first.
            list.twin_use(*resource as This, false, false);
            // The depth target the draw only tests is read in both ways at
            // once: both read states, which its preparation asks for too.
            let (tested, _) = TESTED_DEPTH.get();
            let state = if tested != 0 && tested == *resource {
                TESTED_DEPTH.set((tested, true));
                DEPTH_READ | SHADER_RESOURCE
            } else {
                SHADER_RESOURCE
            };
            let key = crate::list::ensure_state_keyed(list, *resource as This, state);
            deps = if alias.is_some() { crate::moved::Deps::BOUND } else { crate::moved::Deps::of(key).with(source_key) };
            #[cfg(feature = "diagnostics")]
            if tracing::enabled!(tracing::Level::DEBUG)
                && let Some(t) = crate::resource::host_resource(*resource as This)
            {
                // SAFETY: a live resource.
                let d = unsafe { t.GetDesc() };
                if d.Flags.0 & 7 == 0 {
                    tracing::debug!(
                        resource = format_args!("{resource:#x}"),
                        ?d,
                        "a shader reads a texture the title fills"
                    );
                }
            }
        }
        (View::Unordered(resource, _, _), ResourceType::Uav) => {
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(*resource as This);
            // Some compute-written textures are also read by the title CPU.
            list.texture_written(*resource as This);
            // Unordered access to a depth texture is its colour twin's.
            if !list.twin_use(*resource as This, true, true) {
                crate::list::ensure_state(list, *resource as This, UNORDERED_ACCESS);
            }
            deps = crate::moved::Deps::BOUND;
        }
        _ => {}
    }
    deps
}

/// The pixel shaders whose draws get their slots listed
/// ([`State::slots_text`]): `VICTORY_LIST_SLOTS`, hash prefixes separated
/// by commas. None by default.
#[cfg(feature = "diagnostics")]
fn list_slots() -> &'static [String] {
    static LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        std::env::var("VICTORY_LIST_SLOTS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    })
}

/// A fingerprint of the 4 KiB of title memory at `at` (FNV-1a, 64 bits; of
/// 4 KiB of zeros it is always the same value, which `slots.py` knows), or
/// "unreadable".
#[cfg(feature = "diagnostics")]
fn print_4k(at: u64) -> String {
    let mut bytes = [0u8; 4096];
    if at == 0 || !crate::host::read_into(at as *const u8, &mut bytes) {
        return "unreadable".into();
    }
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The `bytes` of title memory at `at`: how many are mapped, and the
/// fingerprints of the first and the last 4 KiB (a texture's smallest
/// levels lie first, its largest last).
#[cfg(feature = "diagnostics")]
fn memory_state(at: u64, bytes: u64) -> String {
    let mapped = crate::texture::mapped_bytes(at as *const u8, bytes as usize);
    let last = at + bytes.saturating_sub(4096);
    format!("memory={at:#x} mapped={mapped}/{bytes} first4k={} last4k={}", print_4k(at), print_4k(last))
}

/// Title texture `this` for the frame listing: its size, whether it has a
/// host copy (not made here), its staging buffer's state, whether the host
/// copied into it, and its memory ([`memory_state`]).
#[cfg(feature = "diagnostics")]
fn texture_state(this: This) -> String {
    let Some((at, desc)) = crate::resource::texture_memory(this) else {
        return "not a texture".into();
    };
    // SAFETY: 56 bytes in the description's layout.
    let words = unsafe { std::ptr::from_ref(&desc).cast::<[u32; 14]>().read_unaligned() };
    let bytes = crate::resource::placed_bytes(&words).unwrap_or(0);
    let staged = match crate::texture::staged_state(this) {
        Some((uploaded, dirty)) => format!("staged=yes uploaded={uploaded} dirty={dirty}"),
        None => "staged=no".into(),
    };
    format!(
        "{}x{} f{} levels={} host_copy={} {staged} host_written={} title_fills={} {}",
        u64::from(words[4]) | u64::from(words[5]) << 32,
        words[6],
        words[8],
        words[7] >> 16,
        crate::resource::host_made(this).is_some(),
        crate::texture::host_wrote(this as usize),
        crate::resource::title_fills(this),
        memory_state(at as u64, bytes)
    )
}

/// A view of the title's heap for the frame listing: a texture with its
/// state ([`texture_state`]; a placed one that has no resource yet with
/// its memory alone), anything else in a few words.
#[cfg(feature = "diagnostics")]
fn view_state(view: Option<&View>) -> String {
    match view {
        None => "no view".into(),
        Some(View::Placed(false, r, d)) if r[0] != 1 => {
            let address = u64::from(d[10]) | u64::from(d[11]) << 32;
            let state = match crate::resource::texture_at_made(address, r) {
                Some(this) => texture_state(this),
                None => format!(
                    "{}x{} f{} levels={} resource=none {}",
                    u64::from(r[4]) | u64::from(r[5]) << 32,
                    r[6],
                    r[8],
                    r[7] >> 16,
                    memory_state(address, crate::resource::placed_bytes(r).unwrap_or(0))
                ),
            };
            // (Last, so that readers of the older lines still find
            // theirs: the level the view starts at, and how many it shows.)
            format!("placed texture view_format={} {state} view_levels={}+{}", d[0], d[4], d[5] as i32)
        }
        Some(View::Shader(r, d)) if crate::resource::texture_memory(*r as This).is_some() => {
            format!(
                "texture object {r:#x} view_format={} {} view_levels={}",
                d.as_ref().map_or(0, |d| d[0]),
                texture_state(*r as This),
                d.as_ref().map_or("all".to_owned(), |d| format!("{}+{}", d[4], d[5] as i32))
            )
        }
        Some(v) => format!("{v:?}").chars().take(80).collect(),
    }
}

/// A view in a few words (diagnostics builds).
#[cfg(feature = "diagnostics")]
fn describe(view: Option<&View>) -> String {
    let texture = |r: This| {
        crate::resource::host_made(r).map(|t| {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            format!("{}x{} f{} flags {:#x} of {r:?}", d.Width, d.Height, d.Format.0, d.Flags.0)
        })
    };
    match view {
        None => "no view".into(),
        Some(v @ View::Shader(r, _)) => texture(*r as This)
            .unwrap_or_else(|| format!("buffer {:?}", crate::descriptor::host::buffer_range(v))),
        Some(v @ View::Unordered(r, ..)) => match texture(*r as This) {
            Some(t) => format!("uav texture {t}"),
            None => format!(
                "uav resource {r:#x} buffer {:?}",
                crate::descriptor::host::buffer_range(v)
            ),
        },
        Some(View::Placed(u, r, d)) => format!(
            "placed uav={u} dim {} {}x{} f{} layout {:#x} at {:#x}",
            r[0],
            u64::from(r[4]) | u64::from(r[5]) << 32,
            r[6],
            r[8],
            r[11],
            u64::from(d[10]) | u64::from(d[11]) << 32
        ),
        // The first four values, as a colour rectangle's constants are.
        Some(View::Constant(address, size))
            if *size >= 16 && crate::texture::committed(*address as *const u8, 16) =>
        {
            // SAFETY: 16 committed bytes of title memory.
            let v = unsafe { (*address as *const [f32; 4]).read_unaligned() };
            format!("Constant({address:#x}, {size}) {v:?}")
        }
        Some(v) => format!("{v:?}").chars().take(60).collect(),
    }
}

/// The console's own primitive topologies.
const TRIANGLE_FAN: u32 = 6;
const RECTANGLES: u32 = 17;
const LINE_LOOP: u32 = 18;
const QUADS: u32 = 19;
const QUAD_STRIP: u32 = 20;

/// Fixed-function state, straight onto the host list.
pub(crate) fn viewports(list: &HostList, viewports: &[D3D12_VIEWPORT]) {
    // SAFETY: an open list.
    unsafe { list.list.RSSetViewports(viewports) };
}

pub(crate) fn scissors(list: &HostList, rects: &[RECT]) {
    // SAFETY: an open list.
    unsafe { list.list.RSSetScissorRects(rects) };
}

pub(crate) fn blend_factor(list: &HostList, factor: Option<&[f32; 4]>) {
    // SAFETY: an open list.
    unsafe { list.list.OMSetBlendFactor(factor) };
}

pub(crate) fn stencil_ref(list: &HostList, reference: u32) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || format!("STENCIL REF {reference:#x}"));
    // SAFETY: an open list.
    unsafe { list.list.OMSetStencilRef(reference) };
}

pub(crate) fn depth_bounds(list: &HostList, min: f32, max: f32) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || {
        format!("DEPTH BOUNDS {min}..{max}")
    });
    if crate::host::host().is_some_and(|h| h.depth_bounds())
        && let Ok(l1) = list.list.cast::<ID3D12GraphicsCommandList1>()
    {
        // SAFETY: an open list on a device that supports depth bounds.
        unsafe { l1.OMSetDepthBounds(min, max) };
    }
}

/// The longest wait, in milliseconds, between two looks at a texture slot
/// whose memory is not there yet (`VICTORY_TEXTURE_LOOK_MS`; unset: about
/// four seconds counted in passes, as before). The looks back off 1, 2, 4,
/// ... frames up to it. Measured (run light-22, `crate::texlate`): from
/// the last look that found a slot's memory away to its upload, half under
/// 0.5 s but nine in ten under 32 s: the memory had come long before.
fn look_ms() -> Option<u64> {
    static MS: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *MS.get_or_init(|| {
        let ms = std::env::var("VICTORY_TEXTURE_LOOK_MS").ok()?.trim().parse::<u64>().ok().filter(|&ms| ms > 0)?;
        tracing::info!(ms, "texture slots waiting for their memory are looked at at least this often (VICTORY_TEXTURE_LOOK_MS)");
        Some(ms)
    })
}

/// The milliseconds of a frame lately (a mean over the last frames), from
/// the pass's frame number and clock.
fn frame_ms(frame: u64, now: u64) -> u64 {
    use std::sync::Mutex;
    static LAST: Mutex<(u64, u64, f64)> = Mutex::new((0, 0, 50.0));
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let (was_frame, was_ms, mean) = *last;
    if frame > was_frame {
        if was_frame != 0 {
            let each = now.saturating_sub(was_ms) as f64 / (frame - was_frame) as f64;
            last.2 = mean * 0.9 + each.clamp(1.0, 2000.0) * 0.1;
        }
        last.0 = frame;
        last.1 = now;
    }
    (last.2 as u64).max(1)
}

/// Per-frame texture staging byte budget scaled from the adapter's local VRAM
/// budget (`None` keeps the 192 MiB 12 GiB baseline).
fn staging_budget_per_frame(vram_budget: Option<u64>) -> u64 {
    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;
    match vram_budget {
        Some(budget) if budget <= 6 * GIB => 96 * MIB,
        Some(budget) if budget >= 20 * GIB => 384 * MIB,
        Some(budget) if budget > 12 * GIB => 256 * MIB,
        _ => 192 * MIB,
    }
}

#[cfg(test)]
mod tests {
    use super::staging_budget_per_frame;

    #[test]
    fn staging_budget_scales_with_vram_budget() {
        const GIB: u64 = 1 << 30;
        const MIB: u64 = 1 << 20;
        assert_eq!(staging_budget_per_frame(None), 192 * MIB);
        assert_eq!(staging_budget_per_frame(Some(4 * GIB)), 96 * MIB);
        assert_eq!(staging_budget_per_frame(Some(6 * GIB)), 96 * MIB);
        assert_eq!(staging_budget_per_frame(Some(8 * GIB)), 192 * MIB);
        assert_eq!(staging_budget_per_frame(Some(12 * GIB)), 192 * MIB);
        assert_eq!(staging_budget_per_frame(Some(13 * GIB)), 256 * MIB);
        assert_eq!(staging_budget_per_frame(Some(14 * GIB)), 256 * MIB);
        assert_eq!(staging_budget_per_frame(Some(16 * GIB)), 256 * MIB);
        assert_eq!(staging_budget_per_frame(Some(20 * GIB)), 384 * MIB);
        assert_eq!(staging_budget_per_frame(Some(24 * GIB)), 384 * MIB);
        assert_eq!(staging_budget_per_frame(Some(32 * GIB)), 384 * MIB);
    }
}

#[cfg(test)]
mod in_place_tests {
    use super::*;

    /// The title's slots a list took for itself are another list's when its
    /// tables are given back (it has run), or when it is dropped without
    /// having run; not before.
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn a_list_has_the_titles_slots_it_took_until_its_tables_are_given_back() {
        crate::descriptor::with_test_view_heap(|heap| {
            let Some(host) = heap.host() else {
                return; // no host GPU
            };
            let at = std::ptr::from_ref(heap) as usize;
            let mut state = State::default();
            state.recording = next_recording();
            let (me, other) = (claimer(state.recording), claimer(next_recording()));
            assert_ne!(me, other);
            assert!(host.claim(2, me));
            state.in_place.insert((at, 2), 7);
            assert!(!host.claim(2, other));
            state.tables_done();
            assert!(state.in_place.is_empty());
            // (Again: nothing left to give back.)
            state.tables_done();
            assert!(host.claim(2, other));
            host.unclaim(2, other);
            let mut dropped = State::default();
            dropped.recording = next_recording();
            assert!(host.claim(3, claimer(dropped.recording)));
            dropped.in_place.insert((at, 3), 9);
            drop(dropped);
            assert_eq!(host.claimed_by(3), 0);
        });
    }

    /// A table of the title's own slots is left as it is only for a reader
    /// that had it brought up to date at the list's present epoch.
    #[test]
    fn a_table_of_the_titles_slots_is_ready_for_its_readers_until_the_list_changes() {
        let mut tables = OwnTables::default();
        let (key, other) = ((0x1000, 7, 0xabcd), (0x1000, 7, 0xabce));
        let (vertex, pixel): (Reader, Reader) = ((1, 4, false, 0), (2, 6, true, 0x40));
        let at = |epoch: u64| crate::listcost::Now { epoch, writes: 1, cards: 0, tested: 0, textures: true, moved: false, life: 1 };
        let ready = |tables: &OwnTables, key, epoch, reader| match tables.ready(key, &at(epoch), reader, |_, _, _| true) {
            OwnReady::Ready(depth) => Some(depth),
            _ => None,
        };
        let none = crate::moved::TableDeps::default();
        assert_eq!(ready(&tables, &key, 5, vertex), None);
        tables.note(key, &at(5), vertex, false, none);
        tables.note(key, &at(5), pixel, true, none);
        assert_eq!(ready(&tables, &key, 5, vertex), Some(false));
        assert_eq!(ready(&tables, &key, 5, pixel), Some(true));
        // Other records at the table, another depth target, another epoch: not.
        assert_eq!(ready(&tables, &other, 5, vertex), None);
        assert_eq!(ready(&tables, &key, 5, (2, 6, true, 0x80)), None);
        assert_eq!(ready(&tables, &key, 6, vertex), None);
        // (Without `crate::moved`, another epoch is not kept whatever moved.)
        assert_eq!(tables.ready(&key, &at(6), vertex, |_, _, _| true), OwnReady::Moved);
        // Read again at the new epoch by one reader: the other's is forgotten.
        tables.note(key, &at(6), vertex, false, none);
        assert_eq!(ready(&tables, &key, 6, vertex), Some(false));
        assert_eq!(ready(&tables, &key, 6, pixel), None);
        assert_eq!(ready(&tables, &key, 5, vertex), None);
        // (Noted twice: once.)
        tables.note(key, &at(6), vertex, false, none);
        assert_eq!(tables.0[&key].readers.len(), 1);
    }

    /// With `crate::moved`, a table read at an earlier epoch is kept while
    /// none of its views' textures moved and the list wrote no title memory.
    #[test]
    fn a_table_of_the_titles_slots_is_kept_while_its_textures_do_not_move() {
        use crate::moved::{Deps, TableDeps};
        let mut tables = OwnTables::default();
        let key = (0x1000, 7, 0xabcd);
        let reader: Reader = (1, 4, false, 0);
        let now = |epoch: u64, writes: u64| crate::listcost::Now { epoch, writes, cards: 0, tested: 0, textures: true, moved: true, life: 3 };
        let mut deps = TableDeps::default();
        deps.add(Deps::of(0x50));
        deps.add(Deps::NONE);
        tables.note(key, &now(5, 1), reader, true, deps);
        let mut asked = None;
        let found = tables.ready(&key, &now(9, 1), reader, |life, at, keys| {
            asked = Some((life, at, keys.to_vec()));
            true
        });
        assert_eq!(found, OwnReady::Kept(true));
        assert_eq!(asked, Some((3, 5, vec![0x50])));
        // Stamped with the epoch it was kept at.
        assert_eq!(tables.ready(&key, &now(9, 1), reader, |_, _, _| panic!("not asked")), OwnReady::Ready(true));
        // Its texture moved; the list wrote title memory; a card-only copy: not.
        assert_eq!(tables.ready(&key, &now(10, 1), reader, |_, _, _| false), OwnReady::Moved);
        assert_eq!(tables.ready(&key, &now(10, 2), reader, |_, _, _| true), OwnReady::Moved);
        assert_eq!(tables.ready(&key, &crate::listcost::Now { cards: 1, ..now(10, 1) }, reader, |_, _, _| true), OwnReady::Moved);
        // Of textures not known: by the epoch alone.
        tables.note(key, &now(12, 1), reader, false, TableDeps::BOUND);
        assert_eq!(tables.ready(&key, &now(13, 1), reader, |_, _, _| true), OwnReady::Moved);
        assert_eq!(tables.ready(&key, &now(12, 1), reader, |_, _, _| true), OwnReady::Ready(false));
    }

    /// The records a group reads of a table are hashed where they lie, and a
    /// table counts as shown only while every one of its entries' own host
    /// slots is made from its record.
    #[test]
    fn a_table_of_the_titles_slots_is_shown_while_its_slots_show_its_records() {
        use victory_shader::resource::RootIndexedView;
        crate::descriptor::with_test_view_heap(|heap| {
            let Some(host) = heap.host() else {
                return; // no host GPU
            };
            let entry = |dwords: u32| UsedResource {
                kind: ResourceType::Srv,
                root: RootType::Table,
                table_offset_dwords: dwords,
                lower_bound: 0,
                stride: 0,
                dwords: 8,
                user_data: 0,
                slot: 3,
            };
            let plan = TablePlan::new(&[entry(0), entry(16)], &[] as &[RootIndexedView]);
            let group = &plan.groups[0];
            let mut state = State::default();
            state.set_heaps(&[std::ptr::from_ref(heap).cast()]);
            let table = heap.start + 32;
            // Nothing written: no views, and the host's slots show none.
            let (empty, shown) = state.own_table(group, table).unwrap();
            assert!(shown);
            // A record at the second entry (slot 3 of the heap): another
            // hash, and not shown until the host slot is made from it.
            let handle = table + 64;
            crate::descriptor::create_cbv(std::ptr::null(), &[0x3500_0000, 0, 256, 0], handle);
            let (written, shown) = state.own_table(group, table).unwrap();
            assert_ne!(written, empty);
            assert!(!shown);
            let words = crate::descriptor::record_at(handle).unwrap();
            let key = u64::from(words[2]) << 32 | u64::from(words[1]);
            let Some((buffer, _)) = crate::host::host().and_then(|h| h.upload_buffer(1 << 16)) else {
                return;
            };
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            host.constant_in_place(3, key, &View::Constant(0x3500_0000, 256), &buffer, gpu, 256);
            assert_eq!(state.own_table(group, table), Some((written, true)));
            // A table that reaches past the heap has no key.
            assert_eq!(state.own_table(group, heap.start + 3 * 32), None);
        });
    }

    /// `HostHeap::mirror_buffers` makes only slots of buffers' views that are
    /// not made from their records: a constant buffer's record, a slot with
    /// nothing, and fewer than two slots are left to `mirror`, unchanged.
    #[test]
    fn slots_made_together_are_only_buffer_views_not_made() {
        crate::descriptor::with_test_view_heap(|heap| {
            let Some(host) = heap.host() else {
                return; // no host GPU
            };
            let table = heap.start + 32;
            crate::descriptor::create_cbv(std::ptr::null(), &[0x3500_0000, 0, 256, 0], table);
            let slots = [(1, table), (2, table + 32), (3, table + 64)];
            assert_eq!(host.mirror_buffers(&slots), 0);
            assert_eq!(host.mirror_buffers(&slots[..1]), 0);
            assert!(host.shows_none(1) && host.shows_none(2) && host.shows_none(3));
        });
    }

    /// Buffer views' slots made together (`HostHeap::mirror_buffers`) are,
    /// descriptor for descriptor and hold for hold, the slots `mirror` makes
    /// one by one for a draw; a slot made already is left as it is.
    #[test]
    fn buffer_slots_made_together_are_the_slots_made_one_by_one() {
        crate::descriptor::with_test_view_heap_of(64, |heap| {
            let Some(host) = heap.host() else {
                return; // no host GPU
            };
            let start = crate::shadow::own_window_cells(1 << 18) as u64;
            let len = 128u64 << 10;
            crate::shadow::register(start as usize, start, len);
            struct Tidy(u64);
            impl Drop for Tidy {
                fn drop(&mut self) {
                    crate::shadow::unregister(self.0 as usize, self.0);
                }
            }
            let _tidy = Tidy(start);
            let buffer = |slot: u32, first: u32| {
                let resource: [u32; 14] = [1, 0, 0, 0, len as u32, 0, 1, 1 | 1 << 16, 0, 1, 0, 1, 0, 0];
                let mut desc = [0u32; 16];
                desc[..10].copy_from_slice(&[39, 1, 5768, 0, first, 0, 64, 0, 1, 0]);
                (desc[10], desc[11]) = (start as u32, (start >> 32) as u32);
                let handle = heap.start + u64::from(slot) * 32;
                crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &desc, handle);
                handle
            };
            // The same three views at slots 8.. (together) and 16.. (one by one).
            let firsts = [4, 8, 12];
            let together: Vec<(u32, u64)> = firsts.iter().enumerate().map(|(k, &f)| (8 + k as u32, buffer(8 + k as u32, f))).collect();
            let alone: Vec<(u32, u64)> = firsts.iter().enumerate().map(|(k, &f)| (16 + k as u32, buffer(16 + k as u32, f))).collect();
            assert_eq!(host.mirror_buffers(&together), 3);
            for &(index, handle) in &alone {
                host.mirror(index, handle, true);
            }
            for k in 0..3 {
                let (a, b) = (together[k].0, alone[k].0);
                let key = crate::listcost::key_of(crate::descriptor::record_at(together[k].1).unwrap());
                assert!(host.quick_shows(a, key), "slot {a} made from its record");
                assert_eq!(host.slot_bytes(a), host.slot_bytes(b), "descriptor {k}");
                assert_eq!(host.slot_holds(a), host.slot_holds(b), "hold {k}");
                assert!(host.slot_holds(a).is_some());
            }
            // Made already: nothing to do again.
            assert_eq!(host.mirror_buffers(&together), 0);
        });
    }

    /// A table made in one go (`VICTORY_TABLE_BATCH`) is, descriptor for
    /// descriptor, the table made slot by slot: views a draw reads and views
    /// it does not, the same view twice, a slot with nothing, constant
    /// buffers. What that table's slots each hold, this one's list holds
    /// once; and its slots read nothing when the list has given them back.
    #[test]
    fn a_table_made_in_one_go_is_the_table_made_slot_by_slot() {
        use crate::descriptor::host::BATCH_HERE;
        use victory_shader::resource::RootIndexedView;
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        crate::descriptor::with_test_view_heap_of(64, |heap| {
            let Some(views) = heap.host() else {
                return;
            };
            if !views.batches() {
                return; // a heap with raw twins is made slot by slot
            }
            // Memory of the test's own, kept (`crate::shadow::own_window_cells`): what is
            // made over it is not found over another test's.
            let start = crate::shadow::own_window_cells(1 << 18) as u64;
            let len = 128u64 << 10;
            crate::shadow::register(start as usize, start, len);
            struct Tidy(u64);
            impl Drop for Tidy {
                fn drop(&mut self) {
                    crate::shadow::unregister(self.0 as usize, self.0);
                    BATCH_HERE.set(None);
                }
            }
            let _tidy = Tidy(start);
            // The title's table, at its slot 8: a constant buffer, two views,
            // nothing, a view and a constant buffer the shader does not name,
            // and the first view again.
            let table = heap.start + 8 * 32;
            let buffer = |k: u64, first: u32| {
                let resource: [u32; 14] = [1, 0, 0, 0, len as u32, 0, 1, 1 | 1 << 16, 0, 1, 0, 1, 0, 0];
                let mut desc = [0u32; 16];
                desc[..10].copy_from_slice(&[39, 1, 5768, 0, first, 0, 64, 0, 1, 0]);
                (desc[10], desc[11]) = (start as u32, (start >> 32) as u32);
                crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &desc, table + k * 32);
            };
            let constant = |k: u64, at: u64| {
                let address = start + at;
                crate::descriptor::create_cbv(std::ptr::null(), &[address as u32, (address >> 32) as u32, 480, 0], table + k * 32);
            };
            constant(0, 0x4010);
            buffer(1, 4);
            buffer(2, 8);
            buffer(4, 12);
            constant(5, 0x5000);
            buffer(6, 4);
            const SLOTS: u32 = 7;
            let entry = |kind: ResourceType, dwords: u32| UsedResource {
                kind,
                root: RootType::Table,
                table_offset_dwords: dwords,
                lower_bound: 0,
                stride: 0,
                dwords: 8,
                user_data: 0,
                slot: 2,
            };
            let named = [entry(ResourceType::Cbv, 0), entry(ResourceType::Srv, 8), entry(ResourceType::Srv, 16), entry(ResourceType::Srv, 48)];
            let plan = TablePlan::new(&named, &[] as &[RootIndexedView]);
            // The table made by a list of its own: where its upload memory
            // begins (a constant buffer's view names its place there), the
            // state that holds the slots, their first, their descriptors and
            // what each holds of its own.
            let make = |in_one_go: bool| {
                BATCH_HERE.set(Some(in_one_go));
                let list = host.new_list().ok()?;
                let (_, upload, _) = list.scratch_held(256)?;
                let mut state = State::default();
                state.set_heaps(&[std::ptr::from_ref(heap).cast()]);
                state.set_table(false, 2, table);
                let made = state.tables(&list, &plan, false);
                assert_eq!(made.len(), 1);
                let first = made[0].1 / 32;
                assert!(first >= views.count(), "in dynamic slots");
                let bytes: Vec<_> = (0..SLOTS).map(|k| views.slot_bytes(first + k)).collect();
                let holds: Vec<_> = (0..SLOTS).map(|k| views.slot_holds(first + k)).collect();
                Some((list, state, first, upload, bytes, holds))
            };
            let Some((list, state, _, upload, slot_by_slot, holds)) = make(false) else {
                return;
            };
            assert!(state.held.is_empty() && state.batched.is_empty());
            // (Its upload memory goes back, for the next list to take.)
            drop(state);
            drop(list);
            let Some((_list, state, first, upload_again, in_one_go, own)) = make(true) else {
                return;
            };
            let Some(null) = slot_by_slot[3] else {
                return; // descriptors cannot be read here
            };
            assert_eq!(state.batched.len(), 1);
            for k in [1, 2, 3, 4, 6] {
                assert_eq!(in_one_go[k], slot_by_slot[k], "slot {k}");
            }
            // The views are views, the same view is the same descriptor, and
            // the slot with nothing reads nothing either way.
            assert_eq!(in_one_go[1], in_one_go[6]);
            assert!(in_one_go[1] != Some(null) && in_one_go[1] != in_one_go[2] && in_one_go[4] != Some(null));
            // The constant buffers: made as before, slot by slot. Their
            // descriptors name the list's upload memory, so they are the same
            // bytes where the second list was given the first one's.
            assert!(in_one_go[0] != Some(null) && in_one_go[5] != Some(null) && in_one_go[0] != in_one_go[5]);
            if upload == upload_again {
                assert_eq!((in_one_go[0], in_one_go[5]), (slot_by_slot[0], slot_by_slot[5]));
            } else {
                eprintln!("the second list has other upload memory: the constant buffers' descriptors are not compared");
            }
            // What each view's slot held of its own, the list holds once.
            let held: Vec<usize> = state.held.iter().map(|r| r.as_raw() as usize).collect();
            assert_eq!(held.len(), 4, "one hold a view, one for the upload memory");
            for k in [1, 2, 4, 6] {
                assert!(holds[k].is_some_and(|h| held.contains(&h)), "slot {k}");
            }
            assert!(holds[0].is_some() && holds[5].is_some() && holds[3].is_none());
            assert_eq!(held.iter().filter(|h| Some(**h) == holds[1]).count(), 3);
            for (k, own) in own.iter().enumerate() {
                assert_eq!(*own, None, "slot {k}");
            }
            // Given back: every slot of the table reads nothing.
            drop(state);
            for k in 0..SLOTS {
                assert_eq!(views.slot_bytes(first + k), Some(null), "slot {k}");
            }
        });
    }

    /// A table bound by the run its fill left (`crate::bindholders`) is,
    /// descriptor for descriptor, what the old way makes of its records: the
    /// views a draw reads, one it does not, the same view twice, a slot with
    /// nothing; a constant buffer (a root view) reads nothing. The fill of
    /// the same records by the same holders again takes the stored
    /// descriptors; a table whose records changed after its fill is not
    /// bound by its run.
    #[test]
    fn a_table_bound_by_its_run_is_the_table_made_from_its_records() {
        use victory_shader::resource::RootIndexedView;
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        crate::descriptor::with_test_view_heap_of(64, |heap| {
            let Some(views) = heap.host() else {
                return;
            };
            if !views.batches() {
                return; // a heap with raw twins is not bound by runs
            }
            let start = crate::shadow::own_window_cells(1 << 18) as u64;
            let len = 128u64 << 10;
            crate::shadow::register(start as usize, start, len);
            struct Tidy(u64);
            impl Drop for Tidy {
                fn drop(&mut self) {
                    crate::shadow::unregister(self.0 as usize, self.0);
                }
            }
            let _tidy = Tidy(start);
            // The title's table at its slot 8, written as its filler would.
            let table = heap.start + 8 * 32;
            let buffer_at = |at: u64, first: u32| {
                let resource: [u32; 14] = [1, 0, 0, 0, len as u32, 0, 1, 1 | 1 << 16, 0, 1, 0, 1, 0, 0];
                let mut desc = [0u32; 16];
                desc[..10].copy_from_slice(&[39, 1, 5768, 0, first, 0, 64, 0, 1, 0]);
                (desc[10], desc[11]) = (start as u32, (start >> 32) as u32);
                crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &desc, at);
            };
            let buffer = |k: u64, first: u32| {
                let resource: [u32; 14] = [1, 0, 0, 0, len as u32, 0, 1, 1 | 1 << 16, 0, 1, 0, 1, 0, 0];
                let mut desc = [0u32; 16];
                desc[..10].copy_from_slice(&[39, 1, 5768, 0, first, 0, 64, 0, 1, 0]);
                (desc[10], desc[11]) = (start as u32, (start >> 32) as u32);
                crate::descriptor::create_placed_srv(std::ptr::null(), &resource, &desc, table + k * 32);
            };
            let address = start + 0x4010;
            crate::descriptor::create_cbv(std::ptr::null(), &[address as u32, (address >> 32) as u32, 480, 0], table);
            buffer(1, 4);
            buffer(2, 8);
            buffer(4, 12);
            buffer(5, 16);
            buffer(6, 4);
            const SLOTS: u32 = 7;
            // Its layout (slot count at +8, run 0's count at +0xb, entries
            // from +0x18: holder slot k, byte offset k * 32) and a context
            // whose run-0 holders (at +0x40) lie outside it.
            let mut layout = [0u8; 0x18 + 4 * SLOTS as usize];
            layout[8..10].copy_from_slice(&(SLOTS as u16).to_le_bytes());
            layout[0xb] = SLOTS as u8;
            for k in 0..SLOTS {
                let entry = k | (k * 32) << 11;
                layout[0x18 + 4 * k as usize..][..4].copy_from_slice(&entry.to_le_bytes());
            }
            let mut context = vec![0u64; 0x40 / 8 + 64];
            let holders = 0x7ff0_0000_0000u64;
            for k in 0..SLOTS as usize {
                // (Slot 3 has no holder: a default record, here nothing.)
                context[0x40 / 8 + k] = if k == 3 { 0 } else { holders + k as u64 * 0x60 };
            }
            let fill = || crate::bindholders::filled_for_test(table, layout.as_ptr() as u64, context.as_ptr() as u64);
            let made_before = crate::bindholders::made_count();
            fill();
            let Some(run) = crate::bindholders::run(table) else {
                return; // no store here
            };
            assert_eq!(run.slots.len(), SLOTS as usize);
            assert!(run.constants);
            assert_eq!(crate::bindholders::made_count() - made_before, 5, "five views made");
            // The same records by the same holders: nothing made again.
            fill();
            assert_eq!(crate::bindholders::made_count() - made_before, 5, "taken from the store");
            let entry = |kind: ResourceType, dwords: u32| UsedResource {
                kind,
                root: RootType::Table,
                table_offset_dwords: dwords,
                lower_bound: 0,
                stride: 0,
                dwords: 8,
                user_data: 0,
                slot: 2,
            };
            let named = [entry(ResourceType::Cbv, 0), entry(ResourceType::Srv, 8), entry(ResourceType::Srv, 16), entry(ResourceType::Srv, 48)];
            let plan = TablePlan::rooted(&named, &[] as &[RootIndexedView], &[]);
            let Ok(list) = host.new_list() else {
                return;
            };
            let mut state = State::default();
            state.set_heaps(&[std::ptr::from_ref(heap).cast()]);
            state.set_table(false, 2, table);
            let group = &plan.groups[0];
            let Some(offset) = state.bind_run(&list, &plan, group, false) else {
                panic!("bound by its run");
            };
            let first = offset / 32;
            assert!(first >= views.count(), "in dynamic slots");
            assert_eq!(state.runs.len(), 1);
            // Bound again by the list: the same slots, nothing copied again.
            assert_eq!(state.bind_run(&list, &plan, group, false), Some(offset));
            assert_eq!((state.runs.len(), state.batched.len()), (1, 1));
            let in_run: Vec<_> = (0..SLOTS).map(|k| views.slot_bytes(first + k)).collect();
            // The old way, slot by slot, in dynamic slots of a list of its own.
            let Some(old) = views.dynamic(SLOTS) else {
                return;
            };
            for k in 0..SLOTS {
                match crate::descriptor::view(table + u64::from(k) * 32) {
                    Some(view) if !matches!(view, View::Constant(..)) => views.make_at(old + k, &view),
                    _ => views.make_null(old + k),
                }
            }
            let made: Vec<_> = (0..SLOTS).map(|k| views.slot_bytes(old + k)).collect();
            let Some(null) = made[3] else {
                return; // descriptors cannot be read here
            };
            for k in [1, 2, 4, 5, 6] {
                assert_eq!(in_run[k], made[k], "slot {k}");
            }
            assert_eq!(in_run[3], Some(null));
            assert_eq!(in_run[0], Some(null), "a constant buffer is a root view");
            assert_eq!(in_run[1], in_run[6]);
            assert!(in_run[1] != in_run[2] && in_run[1] != Some(null));
            views.release(old, SLOTS);
            // Given back: the slots read nothing, the run is let go.
            drop(state);
            for k in 0..SLOTS {
                assert_eq!(views.slot_bytes(first + k), Some(null), "slot {k}");
            }
            // Stage 2: the same table filled with its records taken from where
            // its holders have them (each holder's record pointer at its +0x18
            // names the record our device wrote), never from the table: the
            // run shows the same descriptors, by holder and record (nothing
            // made again) and by the record's address (made once more, then
            // found), and by the record's address (the thread's cell: asked of
            // the store once, then answered until our device writes the
            // record again).
            let mut holder_memory = vec![[0u64; 12]; SLOTS as usize];
            for k in 0..SLOTS as usize {
                holder_memory[k][3] = table + k as u64 * 32;
                if k != 3 {
                    context[0x40 / 8 + k] = holder_memory[k].as_ptr() as u64;
                }
            }
            let fill = || crate::bindholders::filled_for_test(table, layout.as_ptr() as u64, context.as_ptr() as u64);
            let places = |run: &crate::bindholders::Run| -> Vec<Option<crate::descriptor::View>> { run.slots.iter().map(|s| s.side.as_ref().map(|v| v.view.clone())).collect() };
            crate::bindholders::TEST_FROM_HOLDERS.set(true);
            let made_before = crate::bindholders::made_count();
            fill();
            let by_holder = crate::bindholders::run(table).expect("a run from the holders");
            assert_eq!(crate::bindholders::made_count() - made_before, 5, "other holders: made by holder and record");
            fill();
            assert_eq!(crate::bindholders::made_count() - made_before, 5, "then found by them");
            assert_eq!(places(&by_holder), places(&run));
            let made_before = crate::bindholders::made_count();
            crate::bindholders::TEST_AT_RECORD.set(true);
            fill();
            let by_record = crate::bindholders::run(table).expect("a run by the record's address");
            assert_eq!(crate::bindholders::made_count() - made_before, 0, "asked of the store by their records' addresses: nothing made again");
            fill();
            assert_eq!(crate::bindholders::made_count() - made_before, 0, "then answered by the thread's cells");
            assert_eq!(places(&by_record), places(&run));
            assert_eq!(by_record.slots[3].side.is_none(), true, "a slot without a holder or default: nothing");
            // A record our device writes again at the same address: its
            // cell's answer ends there, the fill shows the new view (made
            // once), the other slots are still answered.
            buffer(5, 40);
            fill();
            let rewritten = crate::bindholders::run(table).expect("a run after the record was written again");
            assert_eq!(crate::bindholders::made_count() - made_before, 1, "the record written again is made, nothing else");
            assert_eq!(rewritten.slots[5].side.as_ref().map(|s| s.view.clone()), crate::descriptor::view(table + 5 * 32));
            assert_ne!(places(&rewritten)[5], places(&run)[5]);
            assert_eq!(places(&rewritten)[..5], places(&run)[..5]);
            fill();
            assert_eq!(crate::bindholders::made_count() - made_before, 1, "and answered by its cell from then on");
            // (As it was, for what follows: found in the store again.)
            buffer(5, 16);
            fill();
            assert_eq!(crate::bindholders::made_count() - made_before, 1);
            assert_eq!(places(&crate::bindholders::run(table).expect("a run")), places(&run));
            crate::bindholders::TEST_AT_RECORD.set(false);
            // The fill written down (`VICTORY_BIND_LATE`): nothing is made at
            // the fill; the first ask for the table's run makes it, from the
            // records as they stood at the fill (slot 5's is written again
            // after the fill: the run shows the fill's); a second ask makes
            // nothing and gives the same run.
            crate::bindholders::TEST_LATE.set(true);
            let made_before = crate::bindholders::made_count();
            buffer(5, 44);
            let at_fill = crate::descriptor::view(table + 5 * 32);
            fill();
            assert_eq!(crate::bindholders::made_count() - made_before, 0, "written down: nothing made at the fill");
            buffer(5, 48);
            let late = crate::bindholders::run(table).expect("the run of the fill written down");
            assert_eq!(crate::bindholders::made_count() - made_before, 1, "made by the first ask: the one record not in the store");
            assert_eq!(late.slots[5].side.as_ref().map(|s| s.view.clone()), at_fill, "the record as the filler copied it");
            assert_ne!(at_fill, crate::descriptor::view(table + 5 * 32));
            assert_eq!(places(&late)[..5], places(&run)[..5]);
            assert_eq!(places(&late)[6], places(&run)[6]);
            assert!(late.constants);
            let again = crate::bindholders::run(table).expect("the same run");
            assert!(std::sync::Arc::ptr_eq(&again, &late));
            assert_eq!(crate::bindholders::made_count() - made_before, 1);
            // Handed to the threads that make runs ahead (`VICTORY_BIND_AHEAD`):
            // the run is made without a bind asking, and an ask finds it.
            buffer(5, 52);
            let made_before = crate::bindholders::made_count();
            crate::bindholders::TEST_AHEAD.set(true);
            fill();
            crate::bindholders::TEST_AHEAD.set(false);
            let waited = std::time::Instant::now();
            while crate::bindholders::made_count() == made_before && waited.elapsed() < std::time::Duration::from_secs(5) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(crate::bindholders::made_count() - made_before, 1, "made ahead, by a thread of ours");
            let ahead = crate::bindholders::run(table).expect("the run made ahead");
            assert_eq!(ahead.slots[5].side.as_ref().map(|s| s.view.clone()), crate::descriptor::view(table + 5 * 32));
            assert_eq!(crate::bindholders::made_count() - made_before, 1, "the ask made nothing");
            // Filled again as it was: the run of the fill at the hook's.
            buffer(5, 16);
            fill();
            assert_eq!(places(&crate::bindholders::run(table).expect("a run")), places(&run));
            crate::bindholders::TEST_LATE.set(false);
            // The second filler's table (an object's: layout at +8, table at
            // +0x10; run 0's count at +0xa/+0xb, the record's slot in bits
            // 16-25 of the entry): the same records, then slot 6 rewritten by
            // our device's copy from a scratch record, as `+0x4e31bb0` does
            // after the fill. The run follows the copy, and shows what the old
            // way makes of the table.
            let other = heap.start + 32 * 32;
            let mut layout2 = [0u8; 0x18 + 4 * SLOTS as usize];
            layout2[0xb] = SLOTS as u8;
            for k in 0..SLOTS {
                let entry = k | k << 16;
                layout2[0x18 + 4 * k as usize..][..4].copy_from_slice(&entry.to_le_bytes());
            }
            let object = [0u64, layout2.as_ptr() as u64, other];
            for k in 0..SLOTS as u64 {
                crate::descriptor::copy_simple(std::ptr::null(), 1, other + k * 32, table + k * 32, 0);
            }
            // The first fill only makes the table known (its copies came
            // before that: no slot is noted, so no run is kept); the next
            // fill's copies are noted, and its run is the notes'.
            crate::bindholders::filled_outside_for_test(object.as_ptr() as u64, context.as_ptr() as u64);
            assert!(crate::bindholders::run(other).is_none(), "no run of a table whose named slots our device was not seen to write");
            for k in 0..SLOTS as u64 {
                crate::descriptor::copy_simple(std::ptr::null(), 1, other + k * 32, table + k * 32, 0);
            }
            crate::bindholders::filled_outside_for_test(object.as_ptr() as u64, context.as_ptr() as u64);
            let outside = crate::bindholders::run(other).expect("a run of the object's table");
            assert_eq!(places(&outside), places(&run));
            let scratch = heap.start + 48 * 32;
            buffer_at(scratch, 24);
            crate::descriptor::copy_simple(std::ptr::null(), 1, other + 6 * 32, scratch, 0);
            let patched = crate::bindholders::run(other).expect("the run, brought up to date");
            assert_eq!(patched.slots[6].side.as_ref().map(|s| s.view.clone()), crate::descriptor::view(other + 6 * 32));
            assert_ne!(places(&patched)[6], places(&run)[6], "slot 6 shows the copied view");
            assert_eq!(places(&patched)[..6], places(&run)[..6]);
            // The fill's hook again with nothing copied meanwhile: the table
            // holds what our device last wrote at each slot (slot 6 the
            // scratch record's view, not what holder 6 has), and the run is
            // kept from that, not from the layout's holders.
            crate::bindholders::filled_outside_for_test(object.as_ptr() as u64, context.as_ptr() as u64);
            let again = crate::bindholders::run(other).expect("the run of the second fill");
            assert_eq!(places(&again), places(&patched), "what our device last wrote, slot by slot");
            // A view our device makes in a slot of the table itself: the run
            // follows (nothing is read), and the next fill keeps it.
            buffer_at(other + 2 * 32, 28);
            let made_in = crate::bindholders::run(other).expect("the run, brought up to date");
            assert_eq!(made_in.slots[2].side.as_ref().map(|s| s.view.clone()), crate::descriptor::view(other + 2 * 32));
            assert_ne!(places(&made_in)[2], places(&patched)[2], "slot 2 shows the view made in it");
            crate::bindholders::filled_outside_for_test(object.as_ptr() as u64, context.as_ptr() as u64);
            let kept = crate::bindholders::run(other).expect("the run of the third fill");
            assert_eq!(places(&kept), places(&made_in));
            for k in 0..SLOTS as u64 {
                // SAFETY: a slot of the test's heap.
                let there = unsafe { ((other + k * 32) as *const [u32; 3]).read_unaligned() };
                assert_eq!(kept.slots[k as usize].words, there, "slot {k}: the run's words are the table's");
            }
            crate::bindholders::TEST_FROM_HOLDERS.set(false);
            // A record rewritten after the fill: not bound by the run.
            buffer(6, 20);
            let mut state = State::default();
            state.set_heaps(&[std::ptr::from_ref(heap).cast()]);
            state.set_table(false, 2, table);
            assert_eq!(state.bind_run(&list, &plan, &plan.groups[0], false), None);
            // (The test returns early without a host device or a store: said
            // when it ran whole, for `--nocapture`.)
            eprintln!("bind holders: the fills, the record cells and the second filler's table ran whole");
        });
    }

    /// A view a list made readable is gone through again only when something
    /// changed in the list, or another depth target is tested.
    #[test]
    fn a_view_made_readable_is_remembered_until_the_list_changes() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        let Ok(list) = host.new_list() else {
            return;
        };
        // A record of a view that needs nothing done (a constant buffer's,
        // read as a shader resource).
        let mut record = [0u32; 8];
        let (handle, size) = (std::ptr::from_mut(&mut record) as u64, 256);
        crate::descriptor::create_cbv(std::ptr::null(), &[0x3500_0000, 0, size, 0], handle);
        let words = crate::descriptor::record_at(handle).unwrap();
        let mut ready = ReadyViews::default();
        TESTED_DEPTH.set((0, false));
        assert_eq!(readable_once(&mut ready, &list, ResourceType::Srv, handle), Some(false));
        let first = ready[&words];
        assert_eq!(first, (list.epoch(), 0, false, false));
        // Something changed in the list: gone through again, at the new epoch.
        list.changed_something();
        assert_ne!(list.epoch(), first.0);
        assert_eq!(readable_once(&mut ready, &list, ResourceType::Srv, handle), Some(false));
        assert_eq!(ready[&words].0, list.epoch());
        // Another depth target tested: again.
        TESTED_DEPTH.set((0x40, false));
        assert_eq!(readable_once(&mut ready, &list, ResourceType::Srv, handle), Some(false));
        assert_eq!(ready[&words].1, 0x40);
        TESTED_DEPTH.set((0, false));
        // What is written through is never remembered, and no record is no view.
        ready.clear();
        STORES.set(false);
        assert_eq!(readable_once(&mut ready, &list, ResourceType::Uav, handle), Some(false));
        STORES.set(true);
        assert!(ready.is_empty());
        record = [0; 8];
        assert_eq!(readable_once(&mut ready, &list, ResourceType::Srv, std::ptr::from_ref(&record) as u64), None);
        list.close();
    }
}

#[cfg(test)]
mod record_hash_tests {
    use super::{Few, RecordHash};

    #[test]
    fn a_few_things_are_kept_in_order_however_many() {
        for n in 0..10u32 {
            let mut few: Few<u32, 4> = Few::default();
            (0..n).for_each(|i| few.push(n - i));
            assert_eq!(few.to_vec(), (0..n).map(|i| n - i).collect::<Vec<_>>());
            few.sort_unstable();
            assert_eq!(few.to_vec(), (1..=n).collect::<Vec<_>>());
        }
    }

    #[test]
    fn records_that_differ_hash_apart() {
        let of = |records: &[[u32; 3]]| {
            let mut h = RecordHash::default();
            records.iter().for_each(|r| h.add(*r));
            h.0
        };
        let mut seen = std::collections::HashSet::new();
        // One record, one word or two of it different; runs of zeros; order.
        for a in 0..64u32 {
            for b in 0..64u32 {
                for c in [0, 1, 0x8000_0000, u32::MAX] {
                    assert!(seen.insert(of(&[[a, b, c]])));
                    assert!(seen.insert(of(&[[1, 2, 3], [a, b, c]])));
                    assert!(seen.insert(of(&[[a, b, c], [1, 2, 3], [0, 0, 0]])));
                }
            }
        }
        assert!(seen.insert(of(&[])));
        // (One record of zeros is among the above.)
        let zeros: Vec<u64> = (2..100).map(|n| of(&vec![[0; 3]; n])).collect();
        assert!(zeros.iter().all(|h| seen.insert(*h)));
    }
}

#[cfg(test)]
mod rooted_plan_tests {
    use super::*;

    fn used(kind: ResourceType, slot: u8, dword: u32) -> UsedResource {
        UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords: dword,
            lower_bound: 0,
            stride: 0,
            dwords: 8,
            user_data: slot,
            slot,
        }
    }

    /// With constants as root views a table is gone through for its views
    /// alone: its constant buffers are not among its entries, it does not
    /// count as holding one, and it ends at its last view. A table of constant
    /// buffers only is no table at all. A table the shader still reads a
    /// constant buffer of through the heap stays as it was.
    #[test]
    fn a_rooted_plan_has_the_views_and_no_constant_buffer() {
        let all = [
            used(ResourceType::Srv, 3, 0),
            used(ResourceType::Cbv, 3, 8),
            used(ResourceType::Srv, 3, 16),
            used(ResourceType::Cbv, 3, 40),
            used(ResourceType::Cbv, 5, 0),
            used(ResourceType::Cbv, 7, 0),
            used(ResourceType::Uav, 7, 8),
        ];
        let plain = TablePlan::new(&all, &[]);
        assert!(!plain.rooted);
        assert_eq!(plain.groups.iter().map(|g| (g.slot, g.has_cbv, g.max_dword, g.entries.len())).collect::<Vec<_>>(), [
            (3, true, 40, 4),
            (5, true, 0, 1),
            (7, true, 8, 2),
        ]);
        let rooted = TablePlan::rooted(&all, &[], &[7]);
        assert!(rooted.rooted);
        assert_eq!(rooted.groups.iter().map(|g| (g.slot, g.has_cbv, g.max_dword, g.entries.len())).collect::<Vec<_>>(), [
            (3, false, 16, 2),
            (7, true, 8, 2),
        ]);
        assert!(rooted.groups[0].entries.iter().all(|u| u.kind == ResourceType::Srv));
        assert!(rooted.groups[0].entry(1).is_none() && rooted.groups[0].entry(2).is_some());
        assert_eq!(rooted.direct, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        // Nothing read through the heap anywhere: no constant buffer in any table.
        let none = TablePlan::rooted(&all, &[], &[]);
        assert_eq!(none.groups.iter().map(|g| (g.slot, g.has_cbv, g.has_uav)).collect::<Vec<_>>(), [(3, false, false), (7, false, true)]);
    }
}
