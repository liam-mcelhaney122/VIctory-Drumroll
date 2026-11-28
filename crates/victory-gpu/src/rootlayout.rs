//! One host root signature per title root signature (`VICTORY_TITLE_ROOTS=1`, off by default;
//! precondition P5 of `re_notes/direct.md`, design in `re_notes/rootlayout.md`).
//!
//! Today's host root signature is made per host pipeline from what its translated shaders read
//! (`pipeline::host::HostPipeline::new`), so a root argument the title sets has no host parameter
//! until the next draw's pipeline is known, and every root argument is written again at every
//! draw. Here the host root signature is made from the title's own description alone (the
//! title's blob is the host's serialization: `root.rs`), title parameter `i` is host parameter
//! `i`, our own words have parameters of their own after them, and shaders are translated in the
//! title-roots form (`victory_shader::emit::title_roots`), which reads by slot. A pipeline whose
//! shaders want what such a layout cannot give takes today's path, counted by reason.
//!
//! | title parameter `i` | host parameter `i` | dwords |
//! |---|---|---|
//! | 32-bit constants, n | root constants `b<i> space 3`, n | n |
//! | descriptor table | root constants `b<i> space 3`, 1 (the byte offset in its heap) | 1 |
//! | root CBV | root CBV `b<i> space 1` (a raw root SRV `t<i>` with `VICTORY_PORT_CBV=1`) | 2 |
//! | root SRV, UAV | one-view table `t<i>`/`u<i> space 1` (root descriptor with `VICTORY_ROOT_SRV_DIRECT=1`) | 1 (2) |
//!
//! and for each descriptor table a second parameter, root constants `b<i> space 5` (1), the
//! pixel stage's offset of it: `State::tables` may give each stage a copy of a table as long as
//! that stage reads, so the stages cannot share one offset (run `rl-runB` hung on that);
//! then ours: the host words of the first stage (`b0 space 4`) and of the pixel stage (`b1 space
//! 4`), the strides `t255`, the memory directory `t254` and its faults `u253` where room is left.
//! Static samplers: none; immediate samplers are heap samplers in a block at the top of every
//! host sampler heap ([`sampler_slot`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use victory_shader::RootType;
use victory_shader::emit::{
    HOST_WORD_SPACE, HostShader, ROOT_CBV_SPACE, SLOT_FAULTS, SLOT_MEMORY, SLOT_STRIDES, StaticSampler,
    TITLE_CBV_MOST, TITLE_PIXEL_TABLE_SPACE, TITLE_ROOT_SPACE, title_cbv_space,
};

/// `VICTORY_TITLE_ROOTS=1`, or `VICTORY_AB` naming it: the fixed layouts are made (pipelines keep
/// their title root signature, translations of both forms, the heap sampler block).
pub(crate) fn on() -> bool {
    victory_shader::emit::title_roots_switch()
}

/// Whether `VICTORY_AB` alternates the switch (diagnostics builds): title pipelines then have a
/// host pipeline of each layout.
pub(crate) fn alternates() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        crate::ab::bit("VICTORY_TITLE_ROOTS").is_some()
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        false
    }
}

/// Whether binds use the fixed layouts now: the switch, or under `VICTORY_AB` its phase. A title
/// pipeline then has a host pipeline of each layout (`pipeline.rs` `Pipeline::plain`).
pub(crate) fn active() -> bool {
    on() && crate::opted!("VICTORY_TITLE_ROOTS")
}

/// Whether a title list keeps the layout of its first draw until the title resets it
/// (`crate::draw::State::host`). It matters only where the switch changes in a run (`VICTORY_AB`
/// naming it): the phase changes at a present while lists are being translated, and without this
/// a host list held binds of both layouts and a draw's look-ups could disagree. Both runs that
/// alternated without it lost the device in a phase with the switch on (`rl-ab1`, `rl2-ab2`:
/// `re_notes/rootlayout.md` 14). `VICTORY_TITLE_ROOTS_LATCH=0` takes it away again (to show that).
pub(crate) fn latched() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TITLE_ROOTS_LATCH").is_none_or(|v| v != "0"))
}

/// Where the card has `size` bytes of title memory at `address`, if they lie wholly in the
/// buffer in place a host list already keeps (`held`: the title memory it is of, start and
/// length, and the card's address of its start; a length of 0: none) and the address there is
/// one a raw view takes (on 4 bytes). `crate::draw::State::table_constant` asks this before it
/// looks a buffer up.
pub(crate) fn placed_at(held: (u64, u64, u64), address: u64, size: u64) -> Option<u64> {
    within(held, address, size).filter(|at| at.is_multiple_of(4))
}

/// Where the card has `size` bytes of title memory at `address` in a host buffer that stands
/// for the title memory `held` names (start, length, the card's address of the start; a length
/// of 0: none), if they lie wholly in it; on whatever bytes the address falls.
pub(crate) fn within(held: (u64, u64, u64), address: u64, size: u64) -> Option<u64> {
    let (start, len, gpu) = held;
    let end = address.checked_add(size)?;
    if len == 0 || size == 0 || address < start || end > start.checked_add(len)? {
        return None;
    }
    Some(gpu + (address - start))
}

/// Where the title's graphics buffer as a buffer of ours (`crate::ownbuf`, `B`) has `size`
/// bytes of title memory at `address`: `None` without the owned buffer (`VICTORY_OWN_BUFFER`),
/// before `B` is made, and for bytes not wholly in it. `B` stands for good once made, so its
/// span and address are asked for once (`crate::ownbuf::lookup`) and the answer is worked out
/// from then on: no look-up and no count of a reference for a view.
pub(crate) fn in_owned(address: u64, size: u64) -> Option<u64> {
    static HELD: OnceLock<(u64, u64, u64)> = OnceLock::new();
    if !crate::ownbuf::on() {
        return None;
    }
    let held = match HELD.get() {
        Some(held) => *held,
        None => {
            let b = crate::ownbuf::lookup(address, size)?;
            let (start, len) = b.span();
            *HELD.get_or_init(|| {
                tracing::info!(
                    start = format_args!("{start:#x}"),
                    bytes = len,
                    "raw root views of tables' constant buffers: the owned buffer is there (with VICTORY_TITLE_ROOTS_CBV_OWN a view of its bytes is bound in it and the read told to it; without, such a view is a copy)"
                );
                (start, len, b.gpu(start))
            })
        }
    };
    within(held, address, size)
}

/// `VICTORY_TITLE_ROOTS_RESEND=1` (diagnostics): the fixed layouts, but every root argument sent
/// at every bind as before, so that a fault can be told apart between the layout (and its
/// translations) and the leaving out of what the host list has.
pub(crate) fn resend() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TITLE_ROOTS_RESEND").is_some_and(|v| v == "1"))
}

/// `VICTORY_TITLE_ROOTS_CBV=1` (with the switch; off by default; precondition P4,
/// `re_notes/rootlayout.md` 13): the constant buffers of the title's tables are raw root views
/// of the fixed layouts, a block of them for each of the two stages, and the title-roots
/// translations read them as raw bytes (`victory_shader::emit::title_roots_cbv`).
pub(crate) fn table_views() -> bool {
    on() && victory_shader::emit::title_roots_cbv()
}

/// `VICTORY_TITLE_ROOTS_CBV_PLACE=1` (with [`table_views`]; off by default; with `VICTORY_AB` on
/// and off while the title runs): such a root view is bound at the title's bytes where a host
/// buffer has them in place (renderer port 1's memory, or a place `crate::rootcb::tell` named),
/// on any 4 bytes, instead of at a copy made for the list. Off: always the copy, as
/// `VICTORY_ROOT_CONSTANTS=2` binds it.
pub(crate) fn table_views_in_place() -> bool {
    crate::opted!("VICTORY_TITLE_ROOTS_CBV_PLACE")
}

/// `VICTORY_TITLE_ROOTS_CBV_OWN=1` (with [`table_views`] and the owned buffer,
/// `VICTORY_OWN_BUFFER=1`; off by default; with `VICTORY_AB` on and off while the title runs):
/// such a root view of bytes in the title's graphics buffer is bound in the owned buffer `B`
/// itself ([`in_owned`]), on any 4 bytes, and the list's read is told to the owned buffer when
/// the view is sent (`crate::ownbuf::read_by`), which puts the bytes up ahead of the list's
/// submission. Off: the copy made for the list, filled at its submission (by the processor
/// from the title's memory, or on the card from `B`: `crate::ownbuf::card_fill`).
///
/// [`table_views_in_place`] does not reach into `B` (it would bind there without this
/// switch): the two are apart.
pub(crate) fn table_views_owned() -> bool {
    crate::opted!("VICTORY_TITLE_ROOTS_CBV_OWN")
}

/// A root signature's dwords (D3D12).
pub(crate) const ROOT_DWORDS: u32 = 64;
/// The least host words a stage gets, and the most.
pub(crate) const HOST_WORDS_LEAST: u32 = 4;
pub(crate) const HOST_WORDS_MOST: u32 = 16;

/// A title root parameter, as far as the layout needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TitleParam {
    Constants(u32),
    Table,
    Cbv,
    Srv,
    Uav,
}

/// The title's root signature as the layout needs it: each parameter and its visibility
/// (`D3D12_SHADER_VISIBILITY`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct TitleRoot {
    pub(crate) params: Vec<(TitleParam, i32)>,
    /// Its static samplers (not taken over: see the module notes).
    pub(crate) static_samplers: u32,
}

impl TitleRoot {
    /// The dwords its own parameters take of the title's 64.
    pub(crate) fn dwords(&self) -> u32 {
        self.params
            .iter()
            .map(|(p, _)| match p {
                TitleParam::Constants(n) => *n,
                TitleParam::Table => 1,
                _ => 2,
            })
            .sum()
    }
}

/// What a host parameter is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostKind {
    /// Root constants: count.
    Constants(u32),
    /// Root descriptors.
    Cbv,
    Srv,
    Uav,
    /// One-view tables.
    SrvTable,
    UavTable,
}

impl HostKind {
    pub(crate) fn dwords(self) -> u32 {
        match self {
            HostKind::Constants(n) => n,
            HostKind::SrvTable | HostKind::UavTable => 1,
            _ => 2,
        }
    }
}

/// One host root parameter: kind, register, space, visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HostParam {
    pub(crate) kind: HostKind,
    pub(crate) register: u32,
    pub(crate) space: u32,
    pub(crate) visibility: i32,
}

/// Switches that change the kind of a parameter (global for a run).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Options {
    /// Root SRVs and UAVs as one-view tables (`pipeline::host::bounded_root_srvs`).
    pub(crate) bounded_views: bool,
    /// Root CBVs read as raw root SRVs (`VICTORY_PORT_CBV=1`).
    pub(crate) raw_cbvs: bool,
    /// Raw root views for the constant buffers of the title's tables ([`table_views`]).
    pub(crate) table_views: bool,
}

impl Options {
    pub(crate) fn now() -> Options {
        Options {
            bounded_views: crate::pipeline::host::bounded_root_srvs(),
            raw_cbvs: victory_shader::emit::constants_raw(),
            table_views: table_views(),
        }
    }
}

/// Why a signature has no fixed layout, or a pipeline does not fit one.
pub(crate) type Why = &'static str;

/// The fixed host layout of one title root signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    /// Host parameters: the title's first (title parameter `i` is host parameter `i`), then ours.
    pub(crate) params: Vec<HostParam>,
    pub(crate) title: Vec<TitleParam>,
    /// By title slot: the host parameter of a table's offset as the pixel stage reads it.
    pub(crate) pixel_tables: Vec<Option<u32>>,
    /// The raw root views for the constant buffers of the title's tables ([`table_views`]): the
    /// first host parameter of the first stage's and of the pixel stage's, and how many each
    /// has (0 without the sub-switch; fewer than `TITLE_CBV_MOST` where the dwords are short).
    pub(crate) cbv_views: ([u32; 2], u32),
    /// The host parameters of the host words of the first stage and the pixel stage, and their
    /// dwords (the same for both).
    pub(crate) host_words: ([u32; 2], u32),
    /// Our root views, where there was room: strides, memory directory, faults.
    pub(crate) strides: Option<u32>,
    pub(crate) memory: Option<u32>,
    pub(crate) faults: Option<u32>,
}

impl Layout {
    /// The layout of `title`, a function of it and of `o` alone.
    pub(crate) fn new(title: &TitleRoot, o: Options) -> Result<Layout, Why> {
        let mut params = Vec::with_capacity(title.params.len() + 5);
        for (i, &(p, visibility)) in title.params.iter().enumerate() {
            let register = i as u32;
            let (kind, space) = match p {
                TitleParam::Constants(n) => (HostKind::Constants(n), TITLE_ROOT_SPACE),
                TitleParam::Table => (HostKind::Constants(1), TITLE_ROOT_SPACE),
                TitleParam::Cbv if o.raw_cbvs => (HostKind::Srv, ROOT_CBV_SPACE),
                TitleParam::Cbv => (HostKind::Cbv, ROOT_CBV_SPACE),
                TitleParam::Srv if o.bounded_views => (HostKind::SrvTable, ROOT_CBV_SPACE),
                TitleParam::Srv => (HostKind::Srv, ROOT_CBV_SPACE),
                TitleParam::Uav if o.bounded_views => (HostKind::UavTable, ROOT_CBV_SPACE),
                TitleParam::Uav => (HostKind::Uav, ROOT_CBV_SPACE),
            };
            if i >= usize::from(SLOT_FAULTS) {
                return Err("more parameters than slots below ours");
            }
            if matches!(p, TitleParam::Constants(0)) {
                return Err("a constants parameter of no values");
            }
            params.push(HostParam { kind, register, space, visibility });
        }
        // The pixel stage's table offsets (`TITLE_PIXEL_TABLE_SPACE`).
        let mut pixel_tables = vec![None; title.params.len()];
        for (i, &(p, visibility)) in title.params.iter().enumerate() {
            if p == TitleParam::Table {
                pixel_tables[i] = Some(params.len() as u32);
                params.push(HostParam { kind: HostKind::Constants(1), register: i as u32, space: TITLE_PIXEL_TABLE_SPACE, visibility });
            }
        }
        // Raw root views for the constant buffers of the title's tables ([`table_views`]): as
        // many for each stage as a program reads at most, or as fit beside the least host words
        // (a program that reads more keeps the per-pipeline layout, counted). Visible to every
        // stage: the signature does not know which stages its pipelines have.
        let mut cbv_views = ([0u32; 2], 0u32);
        if o.table_views {
            let used: u32 = params.iter().map(|p| p.kind.dwords()).sum();
            let room = ROOT_DWORDS.saturating_sub(used + 2 * HOST_WORDS_LEAST);
            cbv_views.1 = (room / 4).min(TITLE_CBV_MOST as u32);
            let all = windows::Win32::Graphics::Direct3D12::D3D12_SHADER_VISIBILITY_ALL.0;
            for pixel in [false, true] {
                cbv_views.0[usize::from(pixel)] = params.len() as u32;
                for register in 0..cbv_views.1 {
                    params.push(HostParam { kind: HostKind::Srv, register, space: title_cbv_space(pixel), visibility: all });
                }
            }
        }
        let used: u32 = params.iter().map(|p| p.kind.dwords()).sum();
        let mut room = ROOT_DWORDS.checked_sub(used).ok_or("no room")?;
        room = room.checked_sub(2 * HOST_WORDS_LEAST).ok_or("no room")?;
        let strides = (room >= 2).then(|| {
            room -= 2;
        });
        let memory = (room >= 4).then(|| {
            room -= 4;
        });
        let words = HOST_WORDS_LEAST + (room / 2).min(HOST_WORDS_MOST - HOST_WORDS_LEAST);
        let all = windows::Win32::Graphics::Direct3D12::D3D12_SHADER_VISIBILITY_ALL.0;
        let mut push = |kind, register, space| {
            params.push(HostParam { kind, register, space, visibility: all });
            params.len() as u32 - 1
        };
        let host_words = (
            [
                push(HostKind::Constants(words), victory_shader::emit::host_word_register(false), HOST_WORD_SPACE),
                push(HostKind::Constants(words), victory_shader::emit::host_word_register(true), HOST_WORD_SPACE),
            ],
            words,
        );
        let strides = strides.map(|()| push(HostKind::Srv, u32::from(SLOT_STRIDES), ROOT_CBV_SPACE));
        let (memory, faults) = match memory {
            Some(()) => (
                Some(push(HostKind::Srv, u32::from(SLOT_MEMORY), ROOT_CBV_SPACE)),
                Some(push(HostKind::Uav, u32::from(SLOT_FAULTS), ROOT_CBV_SPACE)),
            ),
            None => (None, None),
        };
        let layout = Layout {
            params,
            title: title.params.iter().map(|p| p.0).collect(),
            pixel_tables,
            cbv_views,
            host_words,
            strides,
            memory,
            faults,
        };
        debug_assert!(layout.dwords() <= ROOT_DWORDS);
        Ok(layout)
    }

    /// The dwords of the whole host signature.
    pub(crate) fn dwords(&self) -> u32 {
        self.params.iter().map(|p| p.kind.dwords()).sum()
    }

    /// The host parameter a stage reads title parameter `slot` from: a table's offset of the
    /// pixel stage has one of its own.
    pub(crate) fn title_param(&self, slot: u8, pixel: bool) -> u32 {
        match self.pixel_tables.get(usize::from(slot)) {
            Some(&Some(param)) if pixel => param,
            _ => u32::from(slot),
        }
    }

    /// The host parameter of the raw root view a stage's program reads its `register`-th
    /// constant buffer of a table through ([`table_views`]).
    pub(crate) fn cbv_param(&self, pixel: bool, register: u8) -> Option<u32> {
        (u32::from(register) < self.cbv_views.1).then(|| self.cbv_views.0[usize::from(pixel)] + u32::from(register))
    }

    /// The host parameter of a stage's host words.
    pub(crate) fn host_words_param(&self, pixel: bool) -> u32 {
        self.host_words.0[usize::from(pixel)]
    }

    /// The host words a translation of the title-roots form reads (one past the last).
    pub(crate) fn host_words_read(s: &HostShader) -> u32 {
        s.user_data
            .iter()
            .filter(|u| matches!(u.root, RootType::Other(_)))
            .map(|u| u.index + 1)
            .max()
            .unwrap_or(0)
    }

    /// Whether a program translated in the title-roots form, of a pixel stage or not, reads only
    /// what this layout gives.
    pub(crate) fn fits(&self, s: &HostShader) -> Result<(), Why> {
        // A table's constant buffer read through a register: one of the stage's raw root views
        // ([`table_views`]), never one read at a computed offset (a root view has no end).
        if s.table_cbvs.root.iter().any(|c| c.dynamic || u32::from(c.register) >= self.cbv_views.1) {
            return Err("table constant buffers");
        }
        for u in &s.user_data {
            match u.root {
                RootType::Other(_) => {}
                RootType::Constants => match self.title.get(usize::from(u.slot)) {
                    Some(&TitleParam::Constants(n)) if u.dword < n => {}
                    Some(TitleParam::Constants(_)) => return Err("constant"),
                    _ => return Err("slot"),
                },
                RootType::Table => match self.title.get(usize::from(u.slot)) {
                    Some(TitleParam::Table) if u.dword == 0 => {}
                    _ => return Err("slot"),
                },
                _ => return Err("slot"),
            }
        }
        if Self::host_words_read(s) > self.host_words.1 {
            return Err("host words");
        }
        let kind = |slot: u8| self.params.get(usize::from(slot)).map(|p| p.kind);
        for &slot in &s.root_cbvs {
            if !matches!(self.title.get(usize::from(slot)), Some(TitleParam::Cbv)) || kind(slot) != Some(HostKind::Cbv) {
                return Err("slot");
            }
        }
        for &slot in &s.root_srvs {
            let ok = match slot {
                SLOT_STRIDES => self.strides.is_some(),
                SLOT_MEMORY => self.memory.is_some(),
                _ => match self.title.get(usize::from(slot)) {
                    Some(TitleParam::Srv) => true,
                    // A root CBV read as raw bytes (`VICTORY_PORT_CBV=1`).
                    Some(TitleParam::Cbv) => kind(slot) == Some(HostKind::Srv),
                    _ => false,
                },
            };
            if !ok {
                return Err(if slot >= SLOT_FAULTS { "ours" } else { "slot" });
            }
        }
        for &slot in &s.root_uavs {
            let ok = match slot {
                SLOT_FAULTS => self.faults.is_some(),
                _ => matches!(self.title.get(usize::from(slot)), Some(TitleParam::Uav)),
            };
            if !ok {
                return Err(if slot >= SLOT_FAULTS { "ours" } else { "slot" });
            }
        }
        Ok(())
    }

    /// The host parameter of a root view a program reads at `slot` (its title slot or ours).
    pub(crate) fn view_param(&self, slot: u8) -> Option<u32> {
        match slot {
            SLOT_STRIDES => self.strides,
            SLOT_MEMORY => self.memory,
            SLOT_FAULTS => self.faults,
            _ => (usize::from(slot) < self.title.len()).then_some(u32::from(slot)),
        }
    }
}

/// The title's description, read back from its blob with the host's deserializer.
#[cfg(windows)]
pub(crate) fn title_root(blob: &[u8]) -> Result<TitleRoot, Why> {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;
    let mut out = std::ptr::null_mut();
    // SAFETY: the blob's bytes; the host writes an interface pointer or fails.
    unsafe {
        D3D12CreateVersionedRootSignatureDeserializer(
            blob.as_ptr().cast(),
            blob.len(),
            &ID3D12VersionedRootSignatureDeserializer::IID,
            &mut out,
        )
    }
    .map_err(|_| "blob")?;
    // SAFETY: the host handed out this interface.
    let d = unsafe { ID3D12VersionedRootSignatureDeserializer::from_raw(out) };
    // SAFETY: the description lives as long as the deserializer.
    let desc = unsafe { d.GetRootSignatureDescAtVersion(D3D_ROOT_SIGNATURE_VERSION_1_1) }.map_err(|_| "blob")?;
    // SAFETY: a 1.1 description, as asked.
    let desc = unsafe { &(*desc).Anonymous.Desc_1_1 };
    let params = if desc.NumParameters == 0 || desc.pParameters.is_null() {
        &[][..]
    } else {
        // SAFETY: the description's own array.
        unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
    };
    let params = params
        .iter()
        .map(|p| {
            let kind = match p.ParameterType {
                // SAFETY: the union member the type names.
                D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => TitleParam::Constants(unsafe { p.Anonymous.Constants.Num32BitValues }),
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => TitleParam::Table,
                D3D12_ROOT_PARAMETER_TYPE_CBV => TitleParam::Cbv,
                D3D12_ROOT_PARAMETER_TYPE_SRV => TitleParam::Srv,
                D3D12_ROOT_PARAMETER_TYPE_UAV => TitleParam::Uav,
                _ => return Err("blob"),
            };
            Ok((kind, p.ShaderVisibility.0))
        })
        .collect::<Result<Vec<_>, Why>>()?;
    Ok(TitleRoot { params, static_samplers: desc.NumStaticSamplers })
}

/// A title root signature's fixed layout and the host root signature made of it.
#[cfg(windows)]
pub(crate) struct Fixed {
    pub(crate) layout: Layout,
    pub(crate) root: windows::Win32::Graphics::Direct3D12::ID3D12RootSignature,
    /// The host's serialization, for the library's names.
    pub(crate) blob: Vec<u8>,
    /// The title's own dwords.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) title_dwords: u32,
}

/// The host root signature of a layout.
#[cfg(windows)]
pub(crate) fn host_root(
    device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
    layout: &Layout,
) -> windows::core::Result<(windows::Win32::Graphics::Direct3D12::ID3D12RootSignature, Vec<u8>)> {
    host_root_with(device, layout, &[])
}

/// The host root signature of a layout with a pipeline's static samplers
/// ([`SamplerMode::Static`]: then one signature per title signature and sampler list; the host
/// hands out one object for equal descriptions).
#[cfg(windows)]
pub(crate) fn host_root_with(
    device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
    layout: &Layout,
    samplers: &[windows::Win32::Graphics::Direct3D12::D3D12_STATIC_SAMPLER_DESC],
) -> windows::core::Result<(windows::Win32::Graphics::Direct3D12::ID3D12RootSignature, Vec<u8>)> {
    use windows::Win32::Graphics::Direct3D12::*;
    let ranges: Vec<Box<D3D12_DESCRIPTOR_RANGE1>> = layout
        .params
        .iter()
        .map(|p| {
            Box::new(D3D12_DESCRIPTOR_RANGE1 {
                RangeType: if p.kind == HostKind::UavTable {
                    D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                } else {
                    D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                },
                NumDescriptors: 1,
                BaseShaderRegister: p.register,
                RegisterSpace: p.space,
                Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
                OffsetInDescriptorsFromTableStart: 0,
            })
        })
        .collect();
    let params: Vec<D3D12_ROOT_PARAMETER1> = layout
        .params
        .iter()
        .zip(&ranges)
        .map(|(p, range)| {
            let descriptor = |kind| D3D12_ROOT_PARAMETER1 {
                ParameterType: kind,
                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                        ShaderRegister: p.register,
                        RegisterSpace: p.space,
                        Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY(p.visibility),
            };
            match p.kind {
                HostKind::Constants(n) => D3D12_ROOT_PARAMETER1 {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                    Anonymous: D3D12_ROOT_PARAMETER1_0 {
                        Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: p.register, RegisterSpace: p.space, Num32BitValues: n },
                    },
                    ShaderVisibility: D3D12_SHADER_VISIBILITY(p.visibility),
                },
                HostKind::Cbv => descriptor(D3D12_ROOT_PARAMETER_TYPE_CBV),
                HostKind::Srv => descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV),
                HostKind::Uav => descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV),
                HostKind::SrvTable | HostKind::UavTable => D3D12_ROOT_PARAMETER1 {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                    Anonymous: D3D12_ROOT_PARAMETER1_0 {
                        DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 { NumDescriptorRanges: 1, pDescriptorRanges: &raw const **range },
                    },
                    ShaderVisibility: D3D12_SHADER_VISIBILITY(p.visibility),
                },
            }
        })
        .collect();
    // (With an input layout allowed: the one signature serves graphics, mesh and compute.)
    crate::pipeline::host::root_signature(device, &params, samplers, false)
}

/// Fixed layouts by the BLAKE3 of the title's blob (with the options of the run).
#[cfg(windows)]
static FIXED: Mutex<Option<HashMap<[u8; 32], Result<Arc<Fixed>, Why>>>> = Mutex::new(None);

/// The fixed layout of the title root signature `blob`, made once.
#[cfg(windows)]
pub(crate) fn fixed(blob: &[u8]) -> Result<Arc<Fixed>, Why> {
    let key = *blake3::hash(blob).as_bytes();
    if let Some(found) = FIXED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(&key) {
        return found.clone();
    }
    let made = (|| {
        let title = title_root(blob)?;
        let layout = Layout::new(&title, Options::now());
        match &layout {
            Ok(l) => tracing::info!(
                parameters = ?title.params,
                title_dwords = title.dwords(),
                host_dwords = l.dwords(),
                host_words = l.host_words.1,
                strides = l.strides.is_some(),
                memory = l.memory.is_some(),
                static_samplers = title.static_samplers,
                "title root signature: fixed host layout (VICTORY_TITLE_ROOTS)"
            ),
            Err(why) => tracing::warn!(
                parameters = ?title.params,
                title_dwords = title.dwords(),
                why,
                "title root signature: no fixed host layout; its pipelines take the per-pipeline layout (VICTORY_TITLE_ROOTS)"
            ),
        }
        let layout = layout?;
        let host = crate::host::host().ok_or("no host")?;
        let (root, blob) = host_root(&host.device, &layout).map_err(|e| {
            tracing::warn!(error = %e, "host refused a fixed root signature");
            "host refused the signature"
        })?;
        Ok(Arc::new(Fixed { layout, root, blob, title_dwords: title.dwords() }))
    })();
    if made.is_ok() {
        SIGNATURES.fetch_add(1, Relaxed);
    }
    FIXED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(key, made.clone());
    made
}

// ---- Immediate samplers as heap samplers --------------------------------------------------

/// Host sampler heaps hold 2,048 slots, the last a null sampler (`descriptor::host`); the block
/// below it holds ours.
pub(crate) const SAMPLER_HEAP: u32 = 2048;
pub(crate) const SAMPLER_BLOCK: u32 = 128;
/// The first slot of our block; the title's samplers must end before it.
pub(crate) const SAMPLER_FIRST: u32 = SAMPLER_HEAP - 1 - SAMPLER_BLOCK;

/// Whether a title sampler heap has reached into our block (then no program in the title-roots
/// form may sample: its pipelines take today's path).
static SAMPLER_ROOM_LOST: AtomicBool = AtomicBool::new(false);

/// Called by a host sampler heap of `count` title slots: how many it may keep.
pub(crate) fn title_samplers(count: u32) -> u32 {
    if count > SAMPLER_FIRST && !SAMPLER_ROOM_LOST.swap(true, Relaxed) {
        tracing::warn!(
            count,
            first = SAMPLER_FIRST,
            "a title sampler heap reaches our block of heap samplers: programs with immediate samplers keep the per-pipeline layout (VICTORY_TITLE_ROOTS)"
        );
    }
    if SAMPLER_ROOM_LOST.load(Relaxed) { count.min(SAMPLER_HEAP - 1) } else { count.min(SAMPLER_FIRST) }
}

/// How the fixed layouts keep the programs' immediate samplers (`VICTORY_TITLE_ROOTS_SAMPLERS`,
/// `re_notes/rootlayout.md` 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SamplerMode {
    /// Heap samplers; those earlier runs met (`known-samplers.bin` in the pipeline cache folder)
    /// are written into every host sampler heap when it is made, so that a warmed run writes no
    /// sampler into a heap lists already use. The default under the switch.
    Early,
    /// `late`: heap samplers registered on first use only, as the first runs had it (`rl-ab1`):
    /// each new one is written from a pipeline worker into every live sampler heap.
    Late,
    /// `static`: no heap samplers; each pipeline's root signature is the fixed layout's
    /// parameters with that pipeline's static samplers (`victory_shader::emit::title_roots_static`).
    Static,
}

pub(crate) fn sampler_mode() -> SamplerMode {
    static MODE: OnceLock<SamplerMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        if victory_shader::emit::title_roots_static() {
            SamplerMode::Static
        } else if std::env::var("VICTORY_TITLE_ROOTS_SAMPLERS").is_ok_and(|v| v.trim() == "late") {
            SamplerMode::Late
        } else {
            SamplerMode::Early
        }
    })
}

/// The samplers earlier runs registered, kept beside the pipeline library.
const SAMPLERS_FILE: &str = "known-samplers.bin";
/// One sampler in that file: its ten fields as little-endian words.
const SAMPLER_BYTES: usize = 40;

fn sampler_bytes(s: &StaticSampler) -> [u8; SAMPLER_BYTES] {
    let words = [
        s.filter,
        s.address[0],
        s.address[1],
        s.address[2],
        s.mip_lod_bias.to_bits(),
        s.max_anisotropy,
        s.comparison,
        s.border,
        s.min_lod.to_bits(),
        s.max_lod.to_bits(),
    ];
    let mut out = [0u8; SAMPLER_BYTES];
    for (to, w) in out.chunks_exact_mut(4).zip(words) {
        to.copy_from_slice(&w.to_le_bytes());
    }
    out
}

fn sampler_of(bytes: &[u8]) -> Option<StaticSampler> {
    let mut w = bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    let mut next = || w.next();
    let s = StaticSampler {
        filter: next()?,
        address: [next()?, next()?, next()?],
        mip_lod_bias: f32::from_bits(next()?),
        max_anisotropy: next()?,
        comparison: next()?,
        border: next()?,
        min_lod: f32::from_bits(next()?),
        max_lod: f32::from_bits(next()?),
    };
    // (Never NaN: `StaticSampler` is `Eq`.)
    (!s.mip_lod_bias.is_nan() && !s.min_lod.is_nan() && !s.max_lod.is_nan()).then_some(s)
}

/// The distinct samplers of a known-samplers file's bytes, in its order, at most the block's.
fn samplers_listed(bytes: &[u8]) -> Vec<StaticSampler> {
    let mut out: Vec<StaticSampler> = Vec::new();
    for s in bytes.chunks_exact(SAMPLER_BYTES).filter_map(sampler_of) {
        if out.len() < SAMPLER_BLOCK as usize && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(windows)]
struct Samplers {
    /// Distinct samplers, slot `SAMPLER_FIRST + k`.
    known: Vec<(StaticSampler, u32)>,
    /// Every host sampler heap: its CPU start and increment (kept alive).
    heaps: Vec<(windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap, usize, u32)>,
    /// Whether the earlier runs' samplers were read ([`SamplerMode::Early`]).
    read: bool,
    /// How many of `known` came from the file.
    early: u32,
    /// Samplers written into heaps that lists may use already: how many, and when the last was
    /// (`crate::host::now_ms`).
    late: (u32, u64),
}

#[cfg(windows)]
static SAMPLERS: Mutex<Samplers> =
    Mutex::new(Samplers { known: Vec::new(), heaps: Vec::new(), read: false, early: 0, late: (0, 0) });

#[cfg(windows)]
impl Samplers {
    /// Takes the earlier runs' samplers into `known`, once, before the first heap or sampler.
    fn read(&mut self) {
        if std::mem::replace(&mut self.read, true) || sampler_mode() != SamplerMode::Early {
            return;
        }
        let Some(dir) = crate::pipeline::library_folder() else { return };
        let listed = samplers_listed(&std::fs::read(dir.join(SAMPLERS_FILE)).unwrap_or_default());
        for s in listed {
            let slot = SAMPLER_FIRST + self.known.len() as u32;
            // (Heaps made before the first asking have none of them yet.)
            for &(_, cpu, step) in &self.heaps {
                write_sampler(&s, cpu, step, slot);
            }
            self.known.push((s, slot));
        }
        self.early = self.known.len() as u32;
        tracing::info!(
            samplers = self.early,
            "heap samplers known from earlier runs, in every host sampler heap from its making (VICTORY_TITLE_ROOTS)"
        );
    }
}

/// For the report when the host device is removed: the heap samplers and whether any was
/// written into live heaps lately.
#[cfg(windows)]
pub(crate) fn removal_note() -> String {
    if !on() {
        return String::new();
    }
    let s = SAMPLERS.lock().unwrap_or_else(|e| e.into_inner());
    let late = match s.late {
        (0, _) => "none written into a live heap in this run".to_owned(),
        (n, at) => format!(
            "{n} written into live heaps in this run, the last {:.1} s ago",
            crate::host::now_ms().saturating_sub(at) as f64 / 1000.0
        ),
    };
    format!(
        "fixed root layouts (VICTORY_TITLE_ROOTS) {}: samplers {:?}, {} heap samplers ({} known from earlier runs; {late}), {} host sampler heaps, {} title signatures",
        if active() { "in use now" } else { "made, not in use now" },
        sampler_mode(),
        s.known.len(),
        s.early,
        s.heaps.len(),
        SIGNATURES.load(Relaxed),
    )
}

/// Whether the host takes anisotropic filtering with point mips (as `HostPipeline::new` asks).
#[cfg(windows)]
fn aniso_point_mip() -> bool {
    use windows::Win32::Graphics::Direct3D12::*;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let Some(host) = crate::host::host() else { return false };
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS19::default();
        // SAFETY: the query writes the structure of the given size.
        unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS19,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        }
        .is_ok()
            && options.AnisoFilterWithPointMipSupported.as_bool()
    })
}

#[cfg(windows)]
fn write_sampler(s: &StaticSampler, cpu: usize, step: u32, slot: u32) {
    use windows::Win32::Graphics::Direct3D12::*;
    let Some(host) = crate::host::host() else { return };
    let desc = D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER(s.filter_for_host(aniso_point_mip()) as i32),
        AddressU: D3D12_TEXTURE_ADDRESS_MODE(s.address[0] as i32),
        AddressV: D3D12_TEXTURE_ADDRESS_MODE(s.address[1] as i32),
        AddressW: D3D12_TEXTURE_ADDRESS_MODE(s.address[2] as i32),
        MipLODBias: s.mip_lod_bias,
        MaxAnisotropy: s.max_anisotropy,
        ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison as i32),
        BorderColor: match s.border {
            // D3D12_STATIC_BORDER_COLOR: transparent black, opaque black, opaque white.
            1 => [0.0, 0.0, 0.0, 1.0],
            2 => [1.0; 4],
            _ => [0.0; 4],
        },
        MinLOD: s.min_lod,
        MaxLOD: s.max_lod,
    };
    let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu + (slot * step) as usize };
    // SAFETY: a slot of our block in a live sampler heap; nothing else writes it.
    unsafe { host.device.CreateSampler(&desc, at) };
}

/// A host sampler heap was made: our block is written into it.
#[cfg(windows)]
pub(crate) fn sampler_heap(heap: &windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap, step: u32) {
    if sampler_mode() == SamplerMode::Static {
        return;
    }
    // SAFETY: a live heap.
    let cpu = unsafe { heap.GetCPUDescriptorHandleForHeapStart().ptr };
    let mut s = SAMPLERS.lock().unwrap_or_else(|e| e.into_inner());
    s.read();
    for &(sampler, slot) in &s.known {
        write_sampler(&sampler, cpu, step, slot);
    }
    s.heaps.push((heap.clone(), cpu, step));
}

/// The slot of the heap sampler standing for an immediate sampler (registered on first use and
/// written into every host sampler heap); `None` when the block is full or a title heap took
/// its room.
#[cfg(windows)]
pub(crate) fn sampler_slot(sampler: &StaticSampler) -> Option<u32> {
    if SAMPLER_ROOM_LOST.load(Relaxed) {
        return None;
    }
    let mut s = SAMPLERS.lock().unwrap_or_else(|e| e.into_inner());
    s.read();
    if let Some(&(_, slot)) = s.known.iter().find(|k| k.0 == *sampler) {
        return Some(slot);
    }
    let k = s.known.len() as u32;
    if k >= SAMPLER_BLOCK {
        return None;
    }
    let slot = SAMPLER_FIRST + k;
    for &(_, cpu, step) in &s.heaps {
        write_sampler(sampler, cpu, step, slot);
    }
    s.known.push((*sampler, slot));
    // Into heaps that lists may be using (the slot itself is read by no pipeline yet: the one
    // that asked is still being made). Said, and kept for the next run.
    if !s.heaps.is_empty() {
        s.late = (s.late.0 + 1, crate::host::now_ms());
    }
    tracing::info!(
        slot,
        heaps = s.heaps.len(),
        known = s.known.len(),
        "a heap sampler registered in the run and written into every live host sampler heap (VICTORY_TITLE_ROOTS)"
    );
    if sampler_mode() == SamplerMode::Early
        && let Some(dir) = crate::pipeline::library_folder()
    {
        use std::io::Write;
        let _ = std::fs::create_dir_all(&dir);
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(SAMPLERS_FILE))
            .and_then(|mut f| f.write_all(&sampler_bytes(sampler)));
        if let Err(e) = written {
            tracing::warn!(error = %e, "a heap sampler was not written to the known samplers' file");
        }
    }
    Some(slot)
}

/// A sampler heap of ours for lists that set none: our block, the rest null samplers.
#[cfg(windows)]
pub(crate) fn own_sampler_heap() -> Option<&'static windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap> {
    use windows::Win32::Graphics::Direct3D12::*;
    static HEAP: OnceLock<Option<ID3D12DescriptorHeap>> = OnceLock::new();
    HEAP.get_or_init(|| {
        let host = crate::host::host()?;
        // SAFETY: plain heap creation; every slot written below.
        unsafe {
            let heap: ID3D12DescriptorHeap = host
                .device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
                    NumDescriptors: SAMPLER_HEAP,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .ok()?;
            let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
            let cpu = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let plain = StaticSampler::from_words([0; 4]);
            for slot in 0..SAMPLER_HEAP {
                write_sampler(&plain, cpu, step, slot);
            }
            sampler_heap(&heap, step);
            crate::host::name(&heap, || "heap samplers of the title-roots layout".to_owned());
            Some(heap)
        }
    })
    .as_ref()
}

// ---- Counters -----------------------------------------------------------------------------

/// What the per-frame line counts.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Count {
    /// Root arguments the title set (constants calls, tables, root views).
    TitleSets,
    /// Host root calls made in `bind`: constants (the user-data block, or the title's
    /// parameters and host words), root views and one-view tables, root signatures.
    HostConstants,
    /// Of the constants calls under a fixed layout: those of our host words.
    HostWords,
    HostViews,
    HostSignatures,
    /// Under the switch: host calls left out because the host list had the same.
    Unchanged,
    /// Draws and dispatches bound with a fixed layout, and with today's.
    FixedBinds,
    PipelineBinds,
    /// Of the views sent: raw root views of tables' constant buffers ([`table_views`]), and
    /// those of them bound at the title's bytes in place ([`table_views_in_place`]).
    TableViews,
    TableViewsInPlace,
    /// Of the views sent: those bound in the owned buffer ([`table_views_owned`]), each with
    /// its read told to it.
    TableViewsOwned,
}
const COUNTS: usize = 11;
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    static LOCAL: std::cell::Cell<([u64; COUNTS], u32)> = const { std::cell::Cell::new(([0; COUNTS], 0)) };
}

/// Counts `n` of `what` (batched per thread).
#[inline]
pub(crate) fn count(what: Count, n: u64) {
    LOCAL.with(|c| {
        let (mut v, mut asked) = c.get();
        v[what as usize] += n;
        asked += 1;
        if asked >= 1024 {
            for (total, n) in COUNTED.iter().zip(v) {
                total.fetch_add(n, Relaxed);
            }
            (v, asked) = ([0; COUNTS], 0);
        }
        c.set((v, asked));
    });
}

/// Pipelines that took today's layout under the switch, by reason (cumulative).
static FALLBACKS: Mutex<Vec<(Why, u64)>> = Mutex::new(Vec::new());
/// Pipelines made with a fixed layout (cumulative), and title signatures with one.
static FIXED_PIPELINES: AtomicU64 = AtomicU64::new(0);
static SIGNATURES: AtomicU64 = AtomicU64::new(0);

/// A pipeline took today's layout for `why`.
pub(crate) fn fell_back(why: Why) {
    let mut f = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner());
    match f.iter_mut().find(|f| f.0 == why) {
        Some(f) => f.1 += 1,
        None => {
            tracing::info!(why, "a pipeline keeps the per-pipeline root layout (VICTORY_TITLE_ROOTS; logged once per reason)");
            f.push((why, 1));
        }
    }
}

/// A pipeline was made with a fixed layout.
pub(crate) fn made_fixed() {
    FIXED_PIPELINES.fetch_add(1, Relaxed);
}

/// `VICTORY_TITLE_ROOTS_CBV_WHY=<file>` (diagnostics of [`table_views`]): a line for each program
/// whose tables' constant buffers the layout has no view for, appended to the file: what the
/// program reads (root parameter, descriptor, bytes) and what the title's signature has.
pub(crate) fn why_no_table_views(layout: &Layout, s: &HostShader, shader: &dyn std::fmt::Debug) {
    // (What the title's signature has: nothing is taken from its ranges; see 13.6.)
    static FILE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let Some(file) = FILE.get_or_init(|| std::env::var_os("VICTORY_TITLE_ROOTS_CBV_WHY").map(Into::into)) else { return };
    use std::io::Write;
    let reads: Vec<(u8, u32, u32, bool)> = s.table_cbvs.root.iter().map(|c| (c.slot, c.descriptor, c.bytes, c.dynamic)).collect();
    let line = format!("{shader:?}: reads (parameter, descriptor, bytes, computed) {reads:?}; the layout has {} views a stage; title parameters {:?}\n", layout.cbv_views.1, layout.title);
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut f| f.write_all(line.as_bytes()));
}

/// Of the fixed-layout pipelines' stages ([`table_views`]): constant buffers of tables read
/// through raw root views, stages that have any, and tables a stage still reads a constant
/// buffer of through the heap (at an offset the program computes, or a descriptor chosen at
/// run time).
static TABLE_VIEWS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A stage of a fixed-layout pipeline reads `views` constant buffers of tables through raw root
/// views and those of `heap` tables through the heap.
pub(crate) fn note_table_views(views: usize, heap: usize) {
    TABLE_VIEWS[0].fetch_add(views as u64, Relaxed);
    TABLE_VIEWS[1].fetch_add(u64::from(views > 0), Relaxed);
    TABLE_VIEWS[2].fetch_add(heap as u64, Relaxed);
}

/// Since the start: pipelines made with a fixed layout, title signatures with one, and the
/// pipelines kept per-pipeline by reason (for `victory warm`, which has no frame lines).
pub(crate) fn summary() -> String {
    let fallbacks = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    format!(
        "{} pipelines and {} title signatures with fixed layouts; table constant buffers as raw root views (VICTORY_TITLE_ROOTS_CBV) {}: {} of them in {} stages, {} tables' still read through the heap; pipelines kept per-pipeline by reason {:?}",
        FIXED_PIPELINES.load(Relaxed),
        SIGNATURES.load(Relaxed),
        if table_views() { "on" } else { "off" },
        TABLE_VIEWS[0].load(Relaxed),
        TABLE_VIEWS[1].load(Relaxed),
        TABLE_VIEWS[2].load(Relaxed),
        fallbacks
    )
}

/// The per-frame line (with the other table lines).
pub(crate) fn line(frames: f64) {
    crate::constplace::line(frames);
    let n = COUNTED.each_ref().map(|t| t.swap(0, Relaxed) as f64 / frames);
    if n.iter().all(|&n| n == 0.0) {
        return;
    }
    let fallbacks = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    tracing::info!(
        "root arguments per frame (VICTORY_TITLE_ROOTS {}): {:.0} set by the title; host calls in binds {:.0} constants ({:.0} of them our host words), {:.0} views and one-view tables ({:.0} of them tables' constant buffers as raw root views, {:.0} of those at the title's bytes in place, {:.0} in the owned buffer), {:.0} root signatures; {:.0} left out as unchanged; binds {:.0} with fixed layouts, {:.0} with per-pipeline ones; since the start {} pipelines and {} title signatures with fixed layouts, pipelines kept per-pipeline by reason {:?}",
        if active() { "on" } else if on() { "off (made)" } else { "off" },
        n[Count::TitleSets as usize],
        n[Count::HostConstants as usize] + n[Count::HostWords as usize],
        n[Count::HostWords as usize],
        n[Count::HostViews as usize],
        n[Count::TableViews as usize],
        n[Count::TableViewsInPlace as usize],
        n[Count::TableViewsOwned as usize],
        n[Count::HostSignatures as usize],
        n[Count::Unchanged as usize],
        n[Count::FixedBinds as usize],
        n[Count::PipelineBinds as usize],
        FIXED_PIPELINES.load(Relaxed),
        SIGNATURES.load(Relaxed),
        fallbacks,
    );
}

// ---- What the host list was sent -----------------------------------------------------------

/// What a host list has of the parameters of one fixed root signature: per host parameter the
/// constants it was given (unset ones `None`) and the address or descriptor of a view.
#[derive(Debug, Default)]
pub(crate) struct Sent {
    /// The host root signature these are of (0: none).
    pub(crate) root: usize,
    pub(crate) constants: Vec<Option<Vec<u32>>>,
    pub(crate) views: Vec<u64>,
}

impl Sent {
    /// The host list was given root signature `root`: what it had is gone.
    pub(crate) fn reset(&mut self, root: usize, params: usize) {
        self.root = root;
        self.constants.clear();
        self.constants.resize(params, None);
        self.views.clear();
        self.views.resize(params, 0);
    }

    /// Of `values` for parameter `param`, the span (first dword, dwords) that differs from what
    /// was sent, recorded as sent; `None` when nothing differs.
    pub(crate) fn constants(&mut self, param: u32, values: &[u32]) -> Option<(u32, u32)> {
        let slot = self.constants.get_mut(param as usize)?;
        let span = match slot {
            Some(old) if old.len() == values.len() => {
                let first = old.iter().zip(values).position(|(a, b)| a != b)?;
                let last = old.iter().zip(values).rposition(|(a, b)| a != b)?;
                (first as u32, (last - first + 1) as u32)
            }
            _ => (0, values.len() as u32),
        };
        *slot = Some(values.to_vec());
        Some(span)
    }

    /// Parameter `param` was given constants other than what [`Sent::constants`] recorded.
    pub(crate) fn forget(&mut self, param: u32) {
        if let Some(slot) = self.constants.get_mut(param as usize) {
            *slot = None;
        }
    }

    /// Whether view `value` (an address or a descriptor) must be sent for `param`; recorded as
    /// sent.
    pub(crate) fn view(&mut self, param: u32, value: u64) -> bool {
        match self.views.get_mut(param as usize) {
            Some(old) if *old == value && value != 0 => false,
            Some(old) => {
                *old = value;
                true
            }
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use victory_shader::emit::{TableCbv, TableCbvs, USER_SAMPLER, UserData};

    const ALL: i32 = 0;
    const VERTEX: i32 = 1;
    const PIXEL: i32 = 5;

    fn every_kind() -> TitleRoot {
        TitleRoot {
            params: vec![
                (TitleParam::Constants(3), VERTEX),
                (TitleParam::Table, PIXEL),
                (TitleParam::Cbv, ALL),
                (TitleParam::Srv, ALL),
                (TitleParam::Uav, ALL),
            ],
            static_samplers: 2,
        }
    }

    const BOUNDED: Options = Options { bounded_views: true, raw_cbvs: false, table_views: false };

    /// Each kind of title parameter maps to the host parameter of the same index, with the
    /// title's visibility; ours follow.
    #[test]
    fn every_kind_of_title_parameter_maps_to_its_host_parameter() {
        let l = Layout::new(&every_kind(), BOUNDED).unwrap();
        let p = |kind, register, space, visibility| HostParam { kind, register, space, visibility };
        assert_eq!(
            l.params[..5],
            [
                p(HostKind::Constants(3), 0, TITLE_ROOT_SPACE, VERTEX),
                p(HostKind::Constants(1), 1, TITLE_ROOT_SPACE, PIXEL),
                p(HostKind::Cbv, 2, ROOT_CBV_SPACE, ALL),
                p(HostKind::SrvTable, 3, ROOT_CBV_SPACE, ALL),
                p(HostKind::UavTable, 4, ROOT_CBV_SPACE, ALL),
            ]
        );
        // The pixel stage's offset of the table: a parameter of its own.
        assert_eq!(l.params[5], p(HostKind::Constants(1), 1, TITLE_PIXEL_TABLE_SPACE, PIXEL));
        assert_eq!(l.pixel_tables, [None, Some(5), None, None, None]);
        assert_eq!((l.title_param(1, false), l.title_param(1, true), l.title_param(0, true)), (1, 5, 0));
        // Title: 3 + 1 + 2 + 1 + 1 = 8, and 1 for the pixel table; ours: strides 2, memory and
        // faults 4, host words 2 x 16 (all the room they may take).
        assert_eq!(l.host_words, ([6, 7], HOST_WORDS_MOST));
        assert_eq!(l.params[6], p(HostKind::Constants(16), 0, HOST_WORD_SPACE, ALL));
        assert_eq!(l.params[7], p(HostKind::Constants(16), 1, HOST_WORD_SPACE, ALL));
        assert_eq!((l.strides, l.memory, l.faults), (Some(8), Some(9), Some(10)));
        assert_eq!(l.params[8], p(HostKind::Srv, 255, ROOT_CBV_SPACE, ALL));
        assert_eq!(l.params[10], p(HostKind::Uav, 253, ROOT_CBV_SPACE, ALL));
        assert_eq!(l.dwords(), 9 + 32 + 6);
        // Root descriptors where asked, raw CBVs as SRVs.
        let direct = Layout::new(&every_kind(), Options { bounded_views: false, raw_cbvs: true, table_views: false }).unwrap();
        let kinds: Vec<HostKind> = direct.params[..5].iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [HostKind::Constants(3), HostKind::Constants(1), HostKind::Srv, HostKind::Srv, HostKind::Uav]);
    }

    /// The layout is the title's and the options' alone: the same description gives the same
    /// layout, whatever pipelines use it.
    #[test]
    fn a_title_signature_has_one_layout() {
        assert_eq!(Layout::new(&every_kind(), BOUNDED), Layout::new(&every_kind().clone(), BOUNDED));
    }

    /// 64 dwords: ours give way in order (host words to their least, then the memory
    /// directory, then the strides), and a signature that leaves no room for the least host
    /// words has no layout.
    #[test]
    fn the_64_dwords_are_kept() {
        let of = |n| TitleRoot { params: vec![(TitleParam::Constants(n), ALL)], static_samplers: 0 };
        for n in 1..=64 {
            match Layout::new(&of(n), BOUNDED) {
                Ok(l) => {
                    assert!(l.dwords() <= ROOT_DWORDS, "{n}: {}", l.dwords());
                    assert!(l.host_words.1 >= HOST_WORDS_LEAST);
                }
                Err(why) => {
                    assert!(n > ROOT_DWORDS - 2 * HOST_WORDS_LEAST, "{n}: {why}");
                    assert_eq!(why, "no room");
                }
            }
        }
        let l = Layout::new(&of(54), BOUNDED).unwrap(); // 10 left: 8 words, 2 strides
        assert_eq!((l.host_words.1, l.strides.is_some(), l.memory.is_some()), (4, true, false));
        let l = Layout::new(&of(56), BOUNDED).unwrap(); // 8 left: the words alone
        assert_eq!((l.host_words.1, l.strides, l.memory), (4, None, None));
        let l = Layout::new(&of(50), BOUNDED).unwrap(); // 14 left: 8, 2, 4
        assert_eq!((l.host_words.1, l.strides.is_some(), l.memory.is_some()), (4, true, true));
        let l = Layout::new(&of(40), BOUNDED).unwrap(); // 24 left: 8, 2, 4, then 10 more words
        assert_eq!(l.host_words.1, 4 + 5);
        assert!(Layout::new(&of(57), BOUNDED).is_err());
    }

    fn shader(user_data: Vec<UserData>, cbvs: Vec<u8>, srvs: Vec<u8>, uavs: Vec<u8>) -> HostShader {
        HostShader {
            stage: victory_shader::HwStage::Ps,
            dxil: Vec::new(),
            user_data,
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: cbvs,
            root_srvs: srvs,
            root_uavs: uavs,
            root_indexed_views: Vec::new(),
            table_cbvs: TableCbvs::default(),
        }
    }

    fn read(slot: u8, root: RootType, dword: u32) -> UserData {
        UserData { index: dword, slot, root, dword }
    }

    /// The words a program of the title-roots form reads are those the layout's parameters
    /// hold: constants by slot and dword, a table's offset, host words within the block, root
    /// views of the right kind; anything else is refused with its reason.
    #[test]
    fn a_program_fits_only_what_the_layout_gives() {
        let l = Layout::new(&every_kind(), BOUNDED).unwrap();
        let ok = shader(
            vec![
                read(0, RootType::Constants, 2),
                read(1, RootType::Table, 0),
                UserData { index: 15, slot: 0, root: RootType::Other(USER_SAMPLER), dword: 3 },
            ],
            vec![2],
            vec![3, SLOT_STRIDES, SLOT_MEMORY],
            vec![4, SLOT_FAULTS],
        );
        assert_eq!(l.fits(&ok), Ok(()));
        let refused = |s: HostShader| l.fits(&s).unwrap_err();
        assert_eq!(refused(shader(vec![read(0, RootType::Constants, 3)], vec![], vec![], vec![])), "constant");
        assert_eq!(refused(shader(vec![read(1, RootType::Constants, 0)], vec![], vec![], vec![])), "slot");
        assert_eq!(refused(shader(vec![read(5, RootType::Table, 0)], vec![], vec![], vec![])), "slot");
        assert_eq!(refused(shader(vec![], vec![3], vec![], vec![])), "slot");
        assert_eq!(refused(shader(vec![], vec![], vec![2], vec![])), "slot");
        assert_eq!(refused(shader(vec![], vec![], vec![], vec![3])), "slot");
        let words = UserData { index: 16, slot: 0, root: RootType::Other(USER_SAMPLER), dword: 0 };
        assert_eq!(refused(shader(vec![words], vec![], vec![], vec![])), "host words");
        let mut cbvs = shader(vec![], vec![], vec![], vec![]);
        cbvs.table_cbvs.root.push(TableCbv { register: 0, slot: 1, descriptor: 0, bytes: 16, dynamic: false });
        assert_eq!(refused(cbvs), "table constant buffers");
        // Ours left out for room.
        let tight = TitleRoot { params: vec![(TitleParam::Constants(56), ALL)], static_samplers: 0 };
        let tight = Layout::new(&tight, BOUNDED).unwrap();
        assert_eq!(tight.fits(&shader(vec![], vec![], vec![SLOT_STRIDES], vec![])), Err("ours"));
        assert_eq!(tight.view_param(SLOT_STRIDES), None);
        assert_eq!(l.view_param(SLOT_FAULTS), Some(10));
        assert_eq!(l.view_param(3), Some(3));
        assert_eq!(l.view_param(5), None);
    }

    /// `VICTORY_TITLE_ROOTS_CBV`: the host signature has a block of raw root views for each of
    /// the two stages, in the stage's space, visible to every stage; a program's reads fit when
    /// each has a view and none is at a computed offset; where the dwords are short the blocks
    /// are smaller, and the layout without the sub-switch is what it was.
    #[test]
    fn a_tables_constant_buffers_are_raw_root_views() {
        let views = Options { table_views: true, ..BOUNDED };
        let l = Layout::new(&every_kind(), views).unwrap();
        let most = TITLE_CBV_MOST as u32;
        // After the title's five parameters and the pixel copy of the table's offset.
        assert_eq!(l.cbv_views, ([6, 6 + most], most));
        assert_eq!(l.params[6], HostParam { kind: HostKind::Srv, register: 0, space: title_cbv_space(false), visibility: ALL });
        assert_eq!(
            l.params[(6 + most + 2) as usize],
            HostParam { kind: HostKind::Srv, register: 2, space: title_cbv_space(true), visibility: ALL }
        );
        assert_eq!((l.cbv_param(false, 0), l.cbv_param(true, 7), l.cbv_param(true, 8)), (Some(6), Some(6 + most + 7), None));
        // 9 dwords of the title's, 32 of the views, the least host words 8: 15 left for the
        // strides (2), the memory directory (4) and 4 more words a stage.
        assert_eq!(l.host_words, ([6 + 2 * most, 7 + 2 * most], HOST_WORDS_LEAST + 4));
        assert_eq!((l.strides.is_some(), l.memory.is_some()), (true, true));
        assert_eq!(l.dwords(), 9 + 32 + 16 + 6);
        // Without the sub-switch the layout is what it was.
        assert_eq!(Layout::new(&every_kind(), BOUNDED).unwrap().cbv_views.1, 0);

        let reads = |register: u8, dynamic: bool| {
            let mut s = shader(vec![], vec![], vec![], vec![]);
            s.table_cbvs.root.push(TableCbv { register, slot: 1, descriptor: 178, bytes: 48, dynamic });
            s
        };
        assert_eq!(l.fits(&reads(7, false)), Ok(()));
        assert_eq!(l.fits(&reads(8, false)), Err("table constant buffers"));
        assert_eq!(l.fits(&reads(0, true)), Err("table constant buffers"));
        assert_eq!(Layout::new(&every_kind(), BOUNDED).unwrap().fits(&reads(0, false)), Err("table constant buffers"));

        // 64 dwords: 30 of the title's leave 26 beside the least host words: 6 views a stage
        // (24 dwords), and 2 dwords for the strides.
        let wide = TitleRoot { params: vec![(TitleParam::Constants(30), ALL)], static_samplers: 0 };
        let l = Layout::new(&wide, views).unwrap();
        assert_eq!((l.cbv_views.1, l.host_words.1, l.strides.is_some(), l.memory.is_some()), (6, HOST_WORDS_LEAST, true, false));
        assert!(l.dwords() <= ROOT_DWORDS);
        // No room at all for views: none, and the layout stands.
        let full = TitleRoot { params: vec![(TitleParam::Constants(54), ALL)], static_samplers: 0 };
        assert_eq!(Layout::new(&full, views).unwrap().cbv_views.1, 0);
    }

    /// The host list is sent only what changed since it was last sent under this signature.
    #[test]
    fn only_what_changed_is_sent_again() {
        let mut s = Sent::default();
        s.reset(7, 4);
        assert_eq!(s.constants(0, &[1, 2, 3, 4]), Some((0, 4)));
        assert_eq!(s.constants(0, &[1, 2, 3, 4]), None);
        assert_eq!(s.constants(0, &[1, 9, 8, 4]), Some((1, 2)));
        assert_eq!(s.constants(0, &[1, 9, 8, 5]), Some((3, 1)));
        assert!(s.view(1, 0x1000));
        assert!(!s.view(1, 0x1000));
        assert!(s.view(1, 0x2000));
        // A new signature (or a list that continues after a cut) has nothing.
        s.reset(7, 4);
        assert_eq!(s.constants(0, &[1, 9, 8, 5]), Some((0, 4)));
        assert!(s.view(1, 0x2000));
        // Out of range: sent, not recorded.
        assert_eq!(s.constants(9, &[1]), None);
        assert!(s.view(9, 1));
    }

    /// The known samplers' file holds each sampler's fields whole, in order, each once.
    #[test]
    fn a_view_in_the_buffer_a_list_keeps_is_an_address_worked_out() {
        // A buffer in place of title memory 0x1000..0x3000, the card's address of its start 0x9000_0000.
        let held = (0x1000, 0x2000, 0x9000_0000);
        assert_eq!(placed_at(held, 0x1000, 64), Some(0x9000_0000));
        // On 16 bytes and not on 256, as the title's constants lie.
        assert_eq!(placed_at(held, 0x1350, 208), Some(0x9000_0350));
        // To the buffer's last byte, and not past it.
        assert_eq!(placed_at(held, 0x2ff0, 16), Some(0x9000_1ff0));
        assert_eq!(placed_at(held, 0x2ff0, 20), None);
        assert_eq!(placed_at(held, 0x3000, 16), None);
        // Not before it, not an address off 4 bytes, not without a buffer, not nothing.
        assert_eq!(placed_at(held, 0xff0, 32), None);
        assert_eq!(placed_at(held, 0x1002, 16), None);
        assert_eq!(placed_at((0x1000, 0, 0x9000_0000), 0x1000, 16), None);
        assert_eq!(placed_at(held, 0x1000, 0), None);
        // No overflow at the top of the address space.
        assert_eq!(placed_at((u64::MAX - 0x100, 0x100, 0), u64::MAX - 8, 16), None);
    }

    #[test]
    fn a_view_in_a_buffer_that_stands_for_title_memory_is_its_offset_there() {
        let held = (0x4000_0000, 0x30_0000, 0x7_0000_0000);
        assert_eq!(within(held, 0x4000_0000, 16), Some(0x7_0000_0000));
        assert_eq!(within(held, 0x4000_1232, 64), Some(0x7_0000_1232), "on whatever bytes it falls");
        assert_eq!(placed_at(held, 0x4000_1232, 64), None, "a raw view takes an address on 4 bytes");
        assert_eq!(placed_at(held, 0x4000_1234, 64), Some(0x7_0000_1234));
        assert_eq!(within(held, 0x402f_ffc0, 64), Some(0x7_002f_ffc0), "its last bytes");
        assert_eq!(within(held, 0x402f_ffc0, 65), None, "across its end");
        assert_eq!(within(held, 0x3fff_fff0, 32), None, "across its start");
        assert_eq!(within(held, u64::MAX - 8, 16), None);
        assert_eq!(within(held, 0x4000_0000, 0), None, "no bytes");
        assert_eq!(within((0, 0, 0), 0x1000, 16), None, "no buffer");
        // Without the owned buffer (or before it is made: no hooks, no globals here) nothing
        // lies in it, and a view goes the way it went.
        assert_eq!(in_owned(0x4000_0000, 16), None);
    }

    #[test]
    fn known_samplers_read_back_as_written() {
        let plain = StaticSampler::from_words([0; 4]);
        let other = StaticSampler { filter: plain.filter | 0x80, comparison: 4, mip_lod_bias: -0.5, max_lod: 12.0, ..plain };
        let mut file = Vec::new();
        for s in [&plain, &other, &plain] {
            file.extend(sampler_bytes(s));
        }
        // (A torn last record is left out.)
        file.extend([1, 2, 3]);
        assert_eq!(samplers_listed(&file), [plain, other]);
        assert_eq!(sampler_of(&sampler_bytes(&other)), Some(other));
        // No more than the block holds.
        let mut many = Vec::new();
        for n in 0..SAMPLER_BLOCK + 9 {
            many.extend(sampler_bytes(&StaticSampler { max_anisotropy: n, ..plain }));
        }
        assert_eq!(samplers_listed(&many).len(), SAMPLER_BLOCK as usize);
    }

    /// The sampler block lies under the null slot, and title heaps are cut to stay below it.
    #[test]
    fn the_sampler_block_sits_under_the_null_slot() {
        assert_eq!(SAMPLER_FIRST + SAMPLER_BLOCK, SAMPLER_HEAP - 1);
        assert_eq!(title_samplers(16), 16);
    }
}

/// On the host device: a title signature serialized by the host maps to one host root
/// signature, which the host accepts, for any number of pipelines.
#[cfg(all(test, windows))]
mod device_tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;

    /// The title's description of every parameter kind, serialized as the title's are (`root.rs`
    /// hands it to the host).
    fn title_blob() -> Vec<u8> {
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 4,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let root = |kind, vis, anon| D3D12_ROOT_PARAMETER { ParameterType: kind, Anonymous: anon, ShaderVisibility: vis };
        let desc = |register| D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: register, RegisterSpace: 0 },
        };
        let params = [
            root(
                D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                D3D12_SHADER_VISIBILITY_VERTEX,
                D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 3 } },
            ),
            root(
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                D3D12_SHADER_VISIBILITY_PIXEL,
                D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range } },
            ),
            root(D3D12_ROOT_PARAMETER_TYPE_CBV, D3D12_SHADER_VISIBILITY_ALL, desc(1)),
            root(D3D12_ROOT_PARAMETER_TYPE_SRV, D3D12_SHADER_VISIBILITY_ALL, desc(5)),
            root(D3D12_ROOT_PARAMETER_TYPE_UAV, D3D12_SHADER_VISIBILITY_ALL, desc(0)),
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            MaxLOD: f32::MAX,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            ..Default::default()
        };
        let d = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        };
        let (mut blob, mut error) = (None, None);
        // SAFETY: a description of live arrays.
        unsafe { D3D12SerializeRootSignature(&d, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, Some(&mut error)) }.unwrap();
        let blob = blob.unwrap();
        // SAFETY: the blob's own bytes.
        unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) }.to_vec()
    }

    #[test]
    fn a_title_blob_reads_back_as_its_parameters() {
        let title = title_root(&title_blob()).unwrap();
        assert_eq!(
            title.params,
            [
                (TitleParam::Constants(3), D3D12_SHADER_VISIBILITY_VERTEX.0),
                (TitleParam::Table, D3D12_SHADER_VISIBILITY_PIXEL.0),
                (TitleParam::Cbv, D3D12_SHADER_VISIBILITY_ALL.0),
                (TitleParam::Srv, D3D12_SHADER_VISIBILITY_ALL.0),
                (TitleParam::Uav, D3D12_SHADER_VISIBILITY_ALL.0),
            ]
        );
        assert_eq!(title.static_samplers, 1);
        assert_eq!(title_root(&[0xff; 64]), Err("blob"));
    }

    /// Made on the host device: the host accepts the fixed signature, and asking again (as
    /// every pipeline of the signature does) gives the same object.
    #[test]
    fn two_pipelines_of_one_title_signature_get_one_host_signature() {
        let Some(_) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let blob = title_blob();
        let a = fixed(&blob).expect("a fixed layout");
        let b = fixed(&blob).expect("a fixed layout");
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(a.layout, Layout::new(&title_root(&blob).unwrap(), Options::now()).unwrap());
        assert_eq!(a.title_dwords, 3 + 1 + 2 + 2 + 2);
    }

    /// The PC `dxc.exe` beside the SDK's `dxil.dll` (`VICTORY_PC_DXC` names another).
    fn dxc() -> Option<std::path::PathBuf> {
        let dxc = match std::env::var_os("VICTORY_PC_DXC") {
            Some(p) => std::path::PathBuf::from(p),
            None => victory_shader::emit::validator::Validator::default_path()?.with_file_name("dxc.exe"),
        };
        dxc.exists().then_some(dxc)
    }

    fn compile(dxc: &std::path::Path, dir: &std::path::Path, name: &str, src: &str, profile: &str) -> Vec<u8> {
        let (hlsl, out) = (dir.join(format!("{name}.hlsl")), dir.join(format!("{name}.dxil")));
        std::fs::write(&hlsl, src).unwrap();
        let status = std::process::Command::new(dxc)
            .args(["-nologo", "-T", profile, "-E", "main", "-Fo"])
            .arg(&out)
            .arg(&hlsl)
            .status()
            .unwrap();
        assert!(status.success(), "dxc failed for {name}");
        std::fs::read(out).unwrap()
    }

    /// Programs that read as the title-roots form does (title parameters by slot in space 3,
    /// host words in space 4, a heap sampler at a host word, a one-view table in space 1) make
    /// a pipeline with the fixed signature on the host device; one that reads a parameter its
    /// stage cannot see (the title's visibility kept) is refused, as `Layout::fits` cannot tell.
    #[test]
    fn programs_of_the_title_roots_form_make_pipelines_with_the_fixed_signature() {
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        let fixed = fixed(&title_blob()).expect("a fixed layout");
        let dir = tempfile::tempdir().unwrap();
        // Parameter 0 (3 constants, vertex), host words of the first stage.
        let vs = compile(
            &dxc,
            dir.path(),
            "vs",
            "cbuffer T0 : register(b0, space3) { uint3 c; };
             cbuffer W : register(b0, space4) { uint w; };
             float4 main(uint id : SV_VertexID) : SV_Position { return float4(c.x + w + id, c.y, c.z, 1); }",
            "vs_6_6",
        );
        // Parameter 1 (the table's offset as the pixel stage reads it), parameter 3 (a root SRV as a one-view table),
        // the pixel stage's host words with a heap sampler's slot.
        let ps = |name: &str, extra: &str| {
            compile(
                &dxc,
                dir.path(),
                name,
                &format!(
                    "cbuffer T1 : register(b1, space5) {{ uint table; }};
                     cbuffer W : register(b1, space4) {{ uint sampler_slot; }};
                     ByteAddressBuffer v : register(t3, space1);
                     {extra}
                     float4 main() : SV_Target {{
                         SamplerState s = SamplerDescriptorHeap[sampler_slot];
                         Texture2D t = ResourceDescriptorHeap[table / 32];
                         return t.Sample(s, float2(0.5, 0.5)) + asfloat(v.Load(0)) + more();
                     }}"
                ),
                "ps_6_6",
            )
        };
        let good = ps("ps", "float more() { return 0; }");
        let unseen = ps("unseen", "cbuffer T0 : register(b0, space3) { uint3 c; }; float more() { return c.x; }");
        let make = |ps: &[u8]| {
            let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                // SAFETY: a borrowed pointer the description never releases.
                pRootSignature: unsafe { std::mem::transmute_copy(&fixed.root) },
                VS: D3D12_SHADER_BYTECODE { pShaderBytecode: vs.as_ptr().cast(), BytecodeLength: vs.len() },
                PS: D3D12_SHADER_BYTECODE { pShaderBytecode: ps.as_ptr().cast(), BytecodeLength: ps.len() },
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            desc.RTVFormats[0] = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
            desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
            // SAFETY: the description points at live data.
            unsafe { host.device.CreateGraphicsPipelineState::<ID3D12PipelineState>(&desc) }
        };
        make(&good).expect("the host makes the pipeline with the fixed signature");
        assert!(make(&unseen).is_err(), "a pixel program read a vertex-only parameter");
    }

    /// A title signature whose table has a view and a constant buffer (descriptors 0 and 1),
    /// serialized as the title's are, and a constants parameter.
    fn table_blob() -> Vec<u8> {
        let ranges = [
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 1,
                BaseShaderRegister: 2,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 0,
            },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
                NumDescriptors: 1,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
            },
        ];
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 500, RegisterSpace: 0, Num32BitValues: 2 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let d = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let (mut blob, mut error) = (None, None);
        // SAFETY: a description of live arrays.
        unsafe { D3D12SerializeRootSignature(&d, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, Some(&mut error)) }.unwrap();
        let blob = blob.unwrap();
        // SAFETY: the blob's own bytes.
        unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) }.to_vec()
    }

    /// The bytes of a constant buffer of four vectors for the tests below.
    fn constants() -> [f32; 16] {
        std::array::from_fn(|i| 0.25 + i as f32 * 1.5)
    }

    /// The compute program both tests run, reading four vectors through `read` and adding them
    /// up weighted by the thread's number. The first 64 threads store their sums in `out`; the
    /// others would only for a sum that cannot come about, so every thread reads and adds and
    /// the time is not that of the stores (537 MB of them a list hid the reads: all eight cases
    /// took 0.92 ms).
    fn summing(decls: &str, read: &str, out: &str, loops: u32) -> String {
        format!(
            "{decls}
             [numthreads(64, 1, 1)]
             void main(uint3 id : SV_DispatchThreadID) {{
                 float4 a = 0;
                 for (uint n = 0; n < {loops}; n++)
                     for (uint i = 0; i < 4; i++)
                         a += {read} * float((id.x & 63) + i + n);
                 if (id.x < 64 || a.x < -1e30)
                     {out}.Store4((id.x & 63) * 16, asuint(a));
             }}"
        )
    }

    /// Where the raw view begins in a source buffer: on 16 bytes, not on 256; and where the
    /// same bytes lie copied on 256 for the constant buffer view.
    const RAW_AT: u64 = 256 * 3 + 16 * 5;
    const COPY_AT: u64 = 256 * 8;
    /// The most groups a dispatch of the tests runs, and the bytes its threads store.
    const GROUPS_MOST: u32 = 65_535;
    const OUT_BYTES: u64 = 4096;

    /// What the two programs need on the card: the fixed layout's signature with the table's
    /// constant buffer as a raw root view, a plain signature with a root constant buffer, the
    /// two pipelines; the constants in the PC's memory shared with the card (as the title's
    /// memory in place is) and in the card's own; an output in the card's memory and one the
    /// processor maps to read it.
    struct Rig {
        raw: (ID3D12RootSignature, ID3D12PipelineState, u32, u32),
        cbv: (ID3D12RootSignature, ID3D12PipelineState),
        shared_source: ID3D12Resource,
        card_source: ID3D12Resource,
        card_out: ID3D12Resource,
        read_back: (ID3D12Resource, *mut u8),
    }

    fn card_buffer(host: &crate::host::Host, size: u64, flags: D3D12_RESOURCE_FLAGS) -> ID3D12Resource {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer in the card's memory.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer)
                .expect("a buffer in the card's memory");
        }
        buffer.unwrap()
    }

    fn rig(host: &crate::host::Host, dxc: &std::path::Path, loops: u32) -> Rig {
        let title = title_root(&table_blob()).unwrap();
        let layout = Layout::new(&title, Options { table_views: true, ..Options::now() }).unwrap();
        let view = layout.cbv_param(false, 0).expect("a raw root view for the constant buffer");
        let faults = layout.faults.expect("room for our views");
        let (raw_root, _) = host_root(&host.device, &layout).expect("the host takes the signature");
        let dir = tempfile::tempdir().unwrap();
        let (register, space) = (0, title_cbv_space(false));
        let raw_code = compile(
            dxc,
            dir.path(),
            "raw",
            &summing(
                &format!(
                    "ByteAddressBuffer k : register(t{register}, space{space});
                     RWByteAddressBuffer o : register(u{SLOT_FAULTS}, space{ROOT_CBV_SPACE});"
                ),
                "asfloat(k.Load4(16 * i))",
                "o",
                loops,
            ),
            "cs_6_6",
        );
        let cbv_code = compile(
            dxc,
            dir.path(),
            "cbv",
            &summing("cbuffer K : register(b0) { float4 v[4]; }; RWByteAddressBuffer o : register(u0);", "v[i]", "o", loops),
            "cs_6_6",
        );
        let root = |kind, register| D3D12_ROOT_PARAMETER {
            ParameterType: kind,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: register, RegisterSpace: 0 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let params = [root(D3D12_ROOT_PARAMETER_TYPE_CBV, 0), root(D3D12_ROOT_PARAMETER_TYPE_UAV, 0)];
        let d = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: 2,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let (mut blob, mut error) = (None, None);
        // SAFETY: a description of live arrays; the blob's own bytes.
        let cbv_root: ID3D12RootSignature = unsafe {
            D3D12SerializeRootSignature(&d, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, Some(&mut error)).unwrap();
            let blob = blob.unwrap();
            host.device
                .CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()))
                .unwrap()
        };
        let pipeline = |root: &ID3D12RootSignature, code: &[u8]| -> ID3D12PipelineState {
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                // SAFETY: a borrowed pointer the description never releases.
                pRootSignature: unsafe { std::mem::transmute_copy(root) },
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            // SAFETY: the description points at live data.
            unsafe { host.device.CreateComputePipelineState(&desc) }.expect("the host makes the pipeline")
        };
        let raw_pso = pipeline(&raw_root, &raw_code);
        let cbv_pso = pipeline(&cbv_root, &cbv_code);
        let (shared_source, mapped) = host.shared_buffer(1 << 16).expect("a buffer the processor maps");
        let bytes: Vec<u8> = constants().iter().flat_map(|f| f.to_le_bytes()).collect();
        // SAFETY: 64 KiB mapped; both places lie inside.
        unsafe {
            std::ptr::write_bytes(mapped, 0xee, 1 << 16);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.add(RAW_AT as usize), bytes.len());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.add(COPY_AT as usize), bytes.len());
        }
        let card_source = card_buffer(host, 1 << 16, D3D12_RESOURCE_FLAG_NONE);
        let card_out = card_buffer(host, OUT_BYTES, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        // The same bytes into the card's memory (buffers move out of the common state and back).
        let list = host.new_list().unwrap();
        // SAFETY: an open list and live buffers of 64 KiB.
        unsafe { list.list.CopyBufferRegion(&card_source, 0, &shared_source, 0, 1 << 16) };
        list.close();
        host.execute(&[&list]);
        let read_back = host.shared_buffer(4096).unwrap();
        Rig { raw: (raw_root, raw_pso, view, faults), cbv: (cbv_root, cbv_pso), shared_source, card_source, card_out, read_back }
    }

    impl Rig {
        /// One list of `dispatches` dispatches of `groups` groups: through the raw root view at
        /// the bytes on 16 (`raw`), or through the constant buffer view at the copy on 256; the
        /// constants read from the card's own memory (`on_card`) or from the PC's shared with it.
        fn run(&self, host: &crate::host::Host, raw: bool, on_card: bool, groups: u32, dispatches: u32) {
            // SAFETY: live buffers.
            let (base, out) = unsafe {
                (if on_card { &self.card_source } else { &self.shared_source }.GetGPUVirtualAddress(), self.card_out.GetGPUVirtualAddress())
            };
            self.run_at(host, raw, base, out, groups, dispatches);
        }

        /// [`Rig::run`] with the constants in the buffer that begins at the card's address
        /// `base` (the raw view at [`RAW_AT`] in it, the constant buffer view at [`COPY_AT`])
        /// and the sums stored at the card's address `out`.
        fn run_at(&self, host: &crate::host::Host, raw: bool, base: u64, out: u64, groups: u32, dispatches: u32) {
            assert!(groups <= GROUPS_MOST);
            let list = host.new_list().unwrap();
            // SAFETY: an open list, live objects, addresses inside live buffers.
            unsafe {
                let l = &list.list;
                if raw {
                    // (The fixed signatures index the heaps directly: heaps first, as `bind` does.)
                    let heaps = [host.fallback_view_heap().cloned(), own_sampler_heap().cloned()];
                    if heaps.iter().all(Option::is_some) {
                        l.SetDescriptorHeaps(&heaps);
                    }
                    l.SetComputeRootSignature(&self.raw.0);
                    l.SetPipelineState(&self.raw.1);
                    l.SetComputeRootShaderResourceView(self.raw.2, base + RAW_AT);
                    l.SetComputeRootUnorderedAccessView(self.raw.3, out);
                } else {
                    l.SetComputeRootSignature(&self.cbv.0);
                    l.SetPipelineState(&self.cbv.1);
                    l.SetComputeRootConstantBufferView(0, base + COPY_AT);
                    l.SetComputeRootUnorderedAccessView(1, out);
                }
                for _ in 0..dispatches {
                    l.Dispatch(groups, 1, 1);
                }
            }
            list.close();
            host.execute(&[&list]);
        }

        /// What the first 64 threads of the last run stored (fetched by a list of its own).
        fn out(&self, host: &crate::host::Host) -> Vec<u32> {
            self.out_of(host, &self.card_out, 0)
        }

        /// [`Rig::out`] of sums stored at `at` in `buffer`.
        fn out_of(&self, host: &crate::host::Host, buffer: &ID3D12Resource, at: u64) -> Vec<u32> {
            let list = host.new_list().unwrap();
            // SAFETY: an open list and live buffers; 1,024 bytes lie in both.
            unsafe { list.list.CopyBufferRegion(&self.read_back.0, 0, buffer, at, 64 * 16) };
            list.close();
            host.execute(&[&list]);
            // SAFETY: 4 KiB mapped; the list that wrote it has run (`execute` waits).
            let bytes = unsafe { std::slice::from_raw_parts(self.read_back.1, 64 * 16) };
            bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
        }
    }

    /// P4 on the card: a program reading a table's constant buffer as raw bytes through the
    /// fixed layout's root view, bound at an address on 16 bytes that is not on 256, computes
    /// what the same program computes through a constant buffer view of the same bytes copied
    /// to an address on 256, and what the processor computes; with the bytes in the PC's
    /// memory shared with the card and in the card's own.
    #[test]
    fn a_raw_root_view_on_16_bytes_reads_what_a_constant_buffer_on_256_reads() {
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        assert!(RAW_AT % 16 == 0 && RAW_AT % 256 != 0 && COPY_AT % 256 == 0);
        let rig = rig(host, &dxc, 1);
        let k = constants();
        for on_card in [false, true] {
            rig.run(host, true, on_card, 1, 1);
            let raw = rig.out(host);
            rig.run(host, false, on_card, 1, 1);
            let cbv = rig.out(host);
            assert_eq!(raw, cbv, "constants in the card's own memory: {on_card}");
            for thread in 0..64usize {
                for lane in 0..4 {
                    let expected: f32 = (0..4).map(|i| k[4 * i + lane] * (thread + i) as f32).sum();
                    let got = f32::from_bits(raw[4 * thread + lane]);
                    assert!((got - expected).abs() <= expected.abs() * 1e-5, "thread {thread} lane {lane}: {got} for {expected}");
                }
            }
        }
        // SAFETY: a plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }

    /// The joint of P4 with the owned buffer on the card (`VICTORY_TITLE_ROOTS_CBV_OWN`,
    /// `crate::draw::State::table_constant`). In a buffer made as the owned buffer makes `B`
    /// (in the card's own memory, and in card memory the processor maps where this PC has it),
    /// a raw root view bound at the address [`placed_at`] works out for a title address reads
    /// the bytes a copy put into the buffer in a submission ahead of the list's own, as the
    /// owned buffer's tellings go up. Each round tells other bytes, so a round that read what
    /// an earlier one put up fails. Views in the pool and in the fifth placeholder, on 16
    /// bytes and not on 256; the sums stored in a buffer of their own, and in `B` itself past
    /// the pool (the title's lists read the pool and write the placeholders in one list).
    #[test]
    fn a_raw_root_view_in_the_owned_buffer_reads_what_was_sent_up_ahead_of_its_list() {
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        let rig = rig(host, &dxc, 1);
        // (Any span the owned buffer believes will do: the processor never touches it here.)
        let e = crate::ownbuf::plausible(0x4000_0000, 0x10_0000, 0x4010_0000, 0x10_0000, 0x4020_0000, 0x10_0000).unwrap();
        let (upload, upload_data) = host.shared_buffer(4096).expect("a buffer the processor maps");
        let mut told = 0u32;
        let mut halves = 0;
        for mapped in [false, true] {
            if mapped && !host.mapped_card_memory() {
                eprintln!("no card memory the processor maps here; that half skipped");
                continue;
            }
            halves += 1;
            let (b, copy) = crate::ownbuf::made_for_test(&host.device, e, mapped).expect("a buffer made as the owned buffer makes its own");
            let (start, len) = copy.span();
            let held = (start, len, copy.gpu(start));
            // SAFETY: a live buffer.
            let b_at = unsafe { b.GetGPUVirtualAddress() };
            assert_eq!(held, (e.start, e.len(), b_at), "the copy that stands for the buffer says where the card has it");
            // Where the sums go when the list stores into the buffer: its fourth placeholder.
            let stored = e.p4 + 0x3_0000 - e.start;
            for view in [e.start + RAW_AT, e.p5 + 0x8_0000 + RAW_AT] {
                let at = placed_at(held, view, 64).expect("in the buffer, on 4 bytes");
                assert_eq!(at, b_at + (view - e.start));
                assert!(at % 16 == 0 && at % 256 != 0);
                for into_b in [false, true] {
                    told += 1;
                    let k: [f32; 16] = constants().map(|v| v + told as f32 * 2.5);
                    let bytes: Vec<u8> = k.iter().flat_map(|f| f.to_le_bytes()).collect();
                    let telling = host.new_list().unwrap();
                    // SAFETY: 4 KiB mapped; an open list and live buffers, 64 bytes inside both.
                    unsafe {
                        std::ptr::copy_nonoverlapping(bytes.as_ptr(), upload_data, bytes.len());
                        telling.list.CopyBufferRegion(&b, view - e.start, &upload, 0, bytes.len() as u64);
                    }
                    telling.close();
                    host.execute(&[&telling]);
                    let sums = if into_b {
                        rig.run_at(host, true, at - RAW_AT, b_at + stored, 1, 1);
                        rig.out_of(host, &b, stored)
                    } else {
                        // SAFETY: a live buffer.
                        rig.run_at(host, true, at - RAW_AT, unsafe { rig.card_out.GetGPUVirtualAddress() }, 1, 1);
                        rig.out(host)
                    };
                    for thread in 0..64usize {
                        for lane in 0..4 {
                            let expected: f32 = (0..4).map(|i| k[4 * i + lane] * (thread + i) as f32).sum();
                            let got = f32::from_bits(sums[4 * thread + lane]);
                            assert!(
                                (got - expected).abs() <= expected.abs() * 1e-5,
                                "telling {told} (mapped {mapped}, view {view:#x}, stored in the buffer {into_b}), thread {thread} lane {lane}: {got} for {expected}"
                            );
                        }
                    }
                }
            }
        }
        println!("{told} tellings read back right through raw root views, in {halves} of the 2 kinds of memory");
        // SAFETY: a plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }

    /// The redirect's bind on the card (`VICTORY_CONSTANTS_IN_PLACE`, `crate::constplace`). In
    /// a buffer made as the owned buffer makes `B` in card memory the processor maps, the
    /// processor stores constants through the mapping, as the title does into its own buffer
    /// under the redirect, and nothing else happens to them: no copy, no fill, no list ahead.
    /// A raw root view bound at the address [`crate::constplace::decide`] gives for the title
    /// address then reads those bytes. Each round stores other bytes, so a round that read an
    /// earlier round's fails. Views in the pool and in both placeholders, on 16 bytes and not
    /// on 256; the sums stored in a buffer of their own, and in `B` itself.
    #[test]
    fn a_raw_root_view_reads_what_the_processor_stored_through_the_buffers_mapping() {
        use crate::constplace::{Buffer, Place, decide};
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        if !host.mapped_card_memory() {
            eprintln!("no card memory the processor maps here; skipped");
            return;
        }
        let rig = rig(host, &dxc, 1);
        let e = crate::ownbuf::plausible(0x4000_0000, 0x10_0000, 0x4010_0000, 0x10_0000, 0x4020_0000, 0x10_0000).unwrap();
        let (b, copy) = crate::ownbuf::made_for_test(&host.device, e, true).expect("a buffer made as the owned buffer makes its own, mapped");
        // SAFETY: a live buffer.
        let b_at = unsafe { b.GetGPUVirtualAddress() };
        let place = Buffer { start: e.start, p4: e.p4, p5: e.p5, end: e.end, gpu: copy.gpu(e.start) };
        assert_eq!(place.gpu, b_at);
        let mut mapping = std::ptr::null_mut();
        // SAFETY: a buffer in card memory the processor maps; the mapping lasts until `Unmap`.
        unsafe { b.Map(0, None, Some(&mut mapping)).expect("the buffer maps") };
        let mapping = mapping.cast::<u8>();
        assert!(!mapping.is_null());
        let stored = e.p4 + 0x3_0000 - e.start;
        let mut rounds = 0u32;
        for view in [e.start + RAW_AT, e.p4 + 0x1_0000 + RAW_AT, e.p5 + 0x8_0000 + RAW_AT] {
            let Place::Card(at) = decide(Some(&place), view, 64, 64, true) else {
                panic!("a view in the buffer on 16 bytes is bound in it");
            };
            assert_eq!(at, b_at + (view - e.start));
            assert!(at % 16 == 0 && at % 256 != 0);
            for into_b in [false, true] {
                rounds += 1;
                let k: [f32; 16] = constants().map(|v| v + rounds as f32 * 3.5);
                let bytes: Vec<u8> = k.iter().flat_map(|f| f.to_le_bytes()).collect();
                // The title's store: the processor writes the mapping. Nothing is copied or told.
                // SAFETY: the mapping covers the buffer; 64 bytes inside it.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapping.add((view - e.start) as usize), bytes.len()) };
                let sums = if into_b {
                    rig.run_at(host, true, at - RAW_AT, b_at + stored, 1, 1);
                    rig.out_of(host, &b, stored)
                } else {
                    // SAFETY: a live buffer.
                    rig.run_at(host, true, at - RAW_AT, unsafe { rig.card_out.GetGPUVirtualAddress() }, 1, 1);
                    rig.out(host)
                };
                for thread in 0..64usize {
                    for lane in 0..4 {
                        let expected: f32 = (0..4).map(|i| k[4 * i + lane] * (thread + i) as f32).sum();
                        let got = f32::from_bits(sums[4 * thread + lane]);
                        assert!(
                            (got - expected).abs() <= expected.abs() * 1e-5,
                            "round {rounds} (view {view:#x}, stored in the buffer {into_b}), thread {thread} lane {lane}: {got} for {expected}"
                        );
                    }
                }
            }
        }
        // SAFETY: the mapping made above; nothing reads it after this.
        unsafe { b.Unmap(0, None) };
        println!("{rounds} stores through the mapping read right through raw root views bound in the buffer, nothing copied");
        // SAFETY: a plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }

    /// `VICTORY_CONSTANTS_TABLE` on the card (`crate::consttable`). The title's constants table
    /// lies in a buffer of ours in card memory the processor maps; the title's copy into it is
    /// recorded on the card at its place in the list ([`crate::host::HostList::table_copy`]),
    /// and views are bound in the buffer. One list: a dispatch reading the table through a raw
    /// root view, the copy of new bytes into the table, the same dispatch again. The first
    /// must add up the bytes the table held before the list, the second the new ones: the
    /// order the console has. With the new bytes in another buffer of the card's (as the
    /// pool's block is under the redirect) and in ordinary memory (through the list's upload
    /// memory, filled at submission). Afterwards the mapping shows the card's bytes.
    #[test]
    fn a_copy_on_the_card_into_the_tables_buffer_is_read_behind_it_and_not_ahead_of_it() {
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        if !host.mapped_card_memory() {
            eprintln!("no card memory the processor maps here; skipped");
            return;
        }
        let rig = rig(host, &dxc, 1);
        let (table, mapped, gpu) = crate::consttable::made_for_test().expect("a buffer made as the tables' is");
        let (pool, pool_mapped, _) = crate::consttable::made_for_test().expect("a second one, for the pool's block");
        assert!(gpu.is_multiple_of(256) && mapped != 0 && pool_mapped != 0);
        let k = |round: u32| -> [f32; 16] { constants().map(|v| v + round as f32 * 3.5) };
        let bytes_of = |k: &[f32; 16]| -> Vec<u8> { k.iter().flat_map(|f| f.to_le_bytes()).collect() };
        let check = |sums: &[u32], k: &[f32; 16], what: &str| {
            for thread in 0..64usize {
                for lane in 0..4 {
                    let expected: f32 = (0..4).map(|i| k[4 * i + lane] * (thread + i) as f32).sum();
                    let got = f32::from_bits(sums[4 * thread + lane]);
                    assert!((got - expected).abs() <= expected.abs() * 1e-5, "{what}, thread {thread} lane {lane}: {got} for {expected}");
                }
            }
        };
        // What the table held before: stored through the mapping, as an earlier frame left it.
        let mut old = k(1);
        // SAFETY: the mapping covers the buffer; 64 bytes inside it.
        unsafe { std::ptr::copy_nonoverlapping(bytes_of(&old).as_ptr(), (mapped as *mut u8).add(RAW_AT as usize), 64) };
        // SAFETY: a live buffer.
        let out = unsafe { rig.card_out.GetGPUVirtualAddress() };
        const BLOCK_AT: usize = 0x300;
        for (round, own) in [(2u32, true), (3, false), (4, true)] {
            let new = k(round);
            let new_bytes = bytes_of(&new);
            if own {
                // The title's array in the pool's block: card memory, written by the processor.
                // SAFETY: the mapping covers the buffer; 64 bytes inside it.
                unsafe { std::ptr::copy_nonoverlapping(new_bytes.as_ptr(), (pool_mapped as *mut u8).add(BLOCK_AT), 64) };
            }
            let list = host.new_list().unwrap();
            let bind = |out_at: u64| {
                // SAFETY: an open list, live objects, addresses inside live buffers.
                unsafe {
                    let l = &list.list;
                    let heaps = [host.fallback_view_heap().cloned(), own_sampler_heap().cloned()];
                    if heaps.iter().all(Option::is_some) {
                        l.SetDescriptorHeaps(&heaps);
                    }
                    l.SetComputeRootSignature(&rig.raw.0);
                    l.SetPipelineState(&rig.raw.1);
                    l.SetComputeRootShaderResourceView(rig.raw.2, gpu + RAW_AT);
                    l.SetComputeRootUnorderedAccessView(rig.raw.3, out + out_at);
                    l.Dispatch(1, 1, 1);
                }
            };
            bind(0);
            let done = if own {
                list.table_copy(&table, RAW_AT, Some((&pool, BLOCK_AT as u64)), 0, 64)
            } else {
                list.table_copy(&table, RAW_AT, None, new_bytes.as_ptr() as usize, 64)
            };
            assert!(done, "round {round}: the copy is recorded");
            bind(1024);
            list.close();
            host.execute(&[&list]);
            let ahead = rig.out_of(host, &rig.card_out, 0);
            let behind = rig.out_of(host, &rig.card_out, 1024);
            check(&ahead, &old, &format!("round {round} (out of the card's buffer: {own}), the view ahead of the copy reads the old bytes"));
            check(&behind, &new, &format!("round {round} (out of the card's buffer: {own}), the view behind the copy reads the new bytes"));
            // SAFETY: the mapping covers the buffer; the list has run (`execute` waits).
            let seen = unsafe { std::slice::from_raw_parts((mapped as *const u8).add(RAW_AT as usize), 64) };
            assert_eq!(seen, &new_bytes[..], "round {round}: the mapping shows what the card copied");
            old = new;
        }
        println!("3 copies on the card into the table's buffer, each read by the view behind it and not by the view ahead of it");
        // SAFETY: a plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }

    /// The cost side of P4 on this card (ignored: a timing, run by name with `--nocapture`):
    /// the same work through the raw root view and through the constant buffer view, with the
    /// constants in the card's own memory and in the PC's memory shared with it (where the
    /// title's memory in place lies today), each thread reading the four vectors once (as a
    /// translated program does) or 8 times, and storing nothing (but the first 64). Lists of
    /// `DISPATCHES` dispatches of 65,535 groups of 64 threads, in turns; the shortest and the
    /// median of 9, as the time `execute` took, and a list of one dispatch for the scale (what
    /// of the time is not the card's work).
    #[test]
    #[ignore]
    fn the_time_of_raw_reads_against_constant_buffer_reads() {
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        const DISPATCHES: u32 = 64;
        let threads = f64::from(DISPATCHES) * f64::from(GROUPS_MOST) * 64.0;
        for loops in [1u32, 8] {
            let rig = rig(host, &dxc, loops);
            let cases = [(true, true), (false, true), (true, false), (false, false)];
            for (raw, on_card) in cases {
                rig.run(host, raw, on_card, GROUPS_MOST, 1);
            }
            let mut ms = vec![Vec::new(); cases.len()];
            let mut one = f64::MAX;
            for _ in 0..9 {
                for (&(raw, on_card), ms) in cases.iter().zip(&mut ms) {
                    let began = std::time::Instant::now();
                    rig.run(host, raw, on_card, GROUPS_MOST, DISPATCHES);
                    ms.push(began.elapsed().as_secs_f64() * 1e3);
                }
                let began = std::time::Instant::now();
                rig.run(host, true, true, GROUPS_MOST, 1);
                one = one.min(began.elapsed().as_secs_f64() * 1e3);
            }
            println!("a list of one dispatch (raw, the card's own memory), shortest: {one:.2} ms");
            for (&(raw, on_card), ms) in cases.iter().zip(&mut ms) {
                ms.sort_by(f64::total_cmp);
                println!(
                    "{} reads of 4 dwords a thread, constants in {}, {}: shortest {:.2} ms, median {:.2} ms for {:.1} million threads ({:.3} ns a thread at the shortest)",
                    4 * loops,
                    if on_card { "the card's own memory" } else { "the PC's memory shared with the card" },
                    if raw { "raw root view on 16 bytes" } else { "constant buffer view on 256 bytes" },
                    ms[0],
                    ms[ms.len() / 2],
                    threads / 1e6,
                    ms[0] * 1e6 / threads,
                );
            }
        }
        // SAFETY: a plain query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }
}
