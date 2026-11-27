//! A recorded frame run with shaders that read their tables' constant buffers through root views
//! (`VICTORY_ROOT_CONSTANTS`, `crate::rootcb`). The capture has those constant buffers as views
//! in heap slots, at the table's base (a root constant of the stage's user data) plus the
//! descriptor's place. So, for a folder of shaders that brings `tables.tsv` (`victory replay
//! --retranslate` writes it):
//!
//! - every recorded root signature gets root views behind its own parameters, as many for each
//!   stage as any pipeline of that signature needs there (the recorded parameters keep their
//!   numbers, so every recorded root argument stays as it is);
//! - in front of every command that runs a pipeline made of such shaders, each of its root views
//!   is bound to what the recorded slot shows at that submission: the same bytes, at the same
//!   address, as the recorded shader read through the heap.
//!
//! What it is good for: the picture and the card's time of the new translation against the
//! recorded one, without the title. What it does not show: the host's own binding
//! (`crate::draw`), which a replay never runs.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::Player;
use crate::replay::wire::{self, Cmd, NONE, slot};

/// A root view to bind for a pipeline: where its table's base is (the root parameter of the
/// stage's user data, the dword in it), the descriptor in the table, and our root parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bind {
    graphics: bool,
    constants: u32,
    dword: u32,
    descriptor: u32,
    param: u32,
}

/// What a replay keeps for constants as root views.
#[derive(Default)]
pub(super) struct TableRoots {
    /// By pipeline: the root views its shaders of the folder read.
    binds: HashMap<u32, Vec<Bind>>,
    /// Whether they are views of buffers (form 2), not constant buffers.
    raw: bool,
    /// The recorded root signatures that were replaced: lists made before hold them by address.
    old: Vec<ID3D12RootSignature>,
    /// Constant buffer views written during the frame: by heap and slot, the submissions they
    /// were written before and what they show then (nothing: no constant buffer).
    late: HashMap<(u32, u32), Vec<(u32, Option<(u32, u64)>)>>,
    /// Zeros, for a root view whose slot shows no constant buffer.
    zeros: Option<(ID3D12Resource, u64)>,
    /// Root views bound for commands, and those of them that found no constant buffer.
    pub(super) bound: std::cell::Cell<(u64, u64)>,
}

/// A shader's line of `tables.tsv`: (register, descriptor, user-data dword of the table's base).
type Registers = Vec<(u32, u32, u32)>;

/// `tables.tsv` of `folder`: the form (`#form` line; 1 without one), and by shader hash its
/// registers. `None`: no such file, or no shader of it has a register.
fn read(folder: &Path) -> Option<(u8, HashMap<String, Registers>)> {
    let text = std::fs::read_to_string(folder.join("tables.tsv")).ok()?;
    parse(&text)
}

fn parse(text: &str) -> Option<(u8, HashMap<String, Registers>)> {
    let mut form = 1;
    let mut by_hash = HashMap::new();
    for line in text.lines() {
        let cells: Vec<&str> = line.split('\t').collect();
        if cells[0] == "#form" {
            form = cells.get(1)?.trim().parse().ok()?;
            continue;
        }
        let Some(root) = cells.get(8).filter(|r| !r.is_empty() && cells[0] != "hash") else {
            continue;
        };
        let mut registers = Registers::new();
        for (n, one) in root.split(';').enumerate() {
            let mut parts = one.split(':');
            let register: u32 = parts.next()?.parse().ok()?;
            let _slot = parts.next()?;
            let descriptor = parts.next()?.parse().ok()?;
            let _bytes = parts.next()?;
            let dword = parts.next()?.parse().ok()?;
            // (The register is the position.)
            if register as usize != n {
                return None;
            }
            registers.push((register, descriptor, dword));
        }
        by_hash.insert(cells[0].to_owned(), registers);
    }
    (!by_hash.is_empty()).then_some((form, by_hash))
}

/// The stage a shader of a pipeline's part of `kind` is visible to in the host's root signatures,
/// and whether it is a graphics stage.
fn visibility(kind: i32) -> Option<(D3D12_SHADER_VISIBILITY, bool)> {
    Some(match D3D12_PIPELINE_STATE_SUBOBJECT_TYPE(kind) {
        D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_VS => (D3D12_SHADER_VISIBILITY_VERTEX, true),
        D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS => (D3D12_SHADER_VISIBILITY_PIXEL, true),
        D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS => (D3D12_SHADER_VISIBILITY_MESH, true),
        D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CS => (D3D12_SHADER_VISIBILITY_ALL, false),
        _ => return None,
    })
}

/// The dwords `params` take of a root signature's 64.
fn dwords(params: &[D3D12_ROOT_PARAMETER1]) -> u32 {
    params
        .iter()
        .map(|p| match p.ParameterType {
            // SAFETY: a parameter of constants holds that description.
            D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => unsafe { p.Anonymous.Constants.Num32BitValues },
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => 1,
            _ => 2,
        })
        .sum()
}

impl Player {
    /// Before the pipelines are made with the shaders of `folder`: if it brings constants as
    /// root views, the recorded root signatures are replaced by ones with those views, and the
    /// binds of each pipeline are worked out. The notes say what was done.
    pub(super) fn root_views_for(&mut self, folder: Option<&Path>) -> Result<()> {
        self.table_roots.binds.clear();
        let Some((form, by_hash)) = folder.and_then(read) else {
            return Ok(());
        };
        let raw = form == 2;
        self.table_roots.raw = raw;
        // By root signature: the pipelines of it, each with its stages' registers.
        type Stage = (D3D12_SHADER_VISIBILITY, bool, Registers);
        let mut by_root: HashMap<u32, Vec<(u32, Vec<Stage>)>> = HashMap::new();
        for p in &self.frame.pipelines {
            let Some(root) = p.parts.iter().find_map(|part| match part {
                wire::Part::Root { root } => Some(*root),
                _ => None,
            }) else {
                continue;
            };
            let mut stages = Vec::new();
            for part in &p.parts {
                let wire::Part::Code { kind, blob } = part else { continue };
                let Some((visible, graphics)) = visibility(*kind) else { continue };
                let Some(registers) = super::title_hash(p, *blob).and_then(|h| by_hash.get(h)) else { continue };
                stages.push((visible, graphics, registers.clone()));
            }
            if !stages.is_empty() {
                by_root.entry(root).or_default().push((p.id, stages));
            }
        }
        let (mut extended, mut full, mut views) = (0, 0, 0);
        for (id, blob) in &self.frame.roots {
            let Some(pipelines) = by_root.get(id) else { continue };
            // SAFETY: a root signature the host serialised; the description lives as long as
            // the deserialiser, and is copied before that goes.
            let made = unsafe {
                let mut raw_deserializer = std::ptr::null_mut();
                D3D12CreateVersionedRootSignatureDeserializer(
                    blob.0.as_ptr().cast(),
                    blob.0.len(),
                    &ID3D12VersionedRootSignatureDeserializer::IID,
                    &mut raw_deserializer,
                )
                .with_context(|| format!("root signature {id}"))?;
                let deserializer = ID3D12VersionedRootSignatureDeserializer::from_raw(raw_deserializer);
                let desc = &*deserializer.GetRootSignatureDescAtVersion(D3D_ROOT_SIGNATURE_VERSION_1_1)?;
                let d = desc.Anonymous.Desc_1_1;
                let recorded: Vec<D3D12_ROOT_PARAMETER1> = if d.NumParameters == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(d.pParameters, d.NumParameters as usize).to_vec()
                };
                let mut params = recorded.clone();
                // The stage's user data: its parameter of constants.
                let constants = |visible: D3D12_SHADER_VISIBILITY| {
                    recorded.iter().position(|p| {
                        p.ParameterType == D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS && p.ShaderVisibility == visible
                    })
                };
                // As many root views a stage as any pipeline of this signature needs there.
                let mut most: Vec<(D3D12_SHADER_VISIBILITY, u32, u32)> = Vec::new();
                for (_, stages) in pipelines {
                    for (visible, _, registers) in stages {
                        match most.iter_mut().find(|m| m.0 == *visible) {
                            Some(m) => m.1 = m.1.max(registers.len() as u32),
                            None => most.push((*visible, registers.len() as u32, 0)),
                        }
                    }
                }
                let need: u32 = most.iter().map(|m| 2 * m.1).sum();
                if dwords(&params) + need > 64 || most.iter().any(|m| constants(m.0).is_none()) {
                    None
                } else {
                    for m in &mut most {
                        m.2 = params.len() as u32;
                        for register in 0..m.1 {
                            params.push(D3D12_ROOT_PARAMETER1 {
                                ParameterType: if raw { D3D12_ROOT_PARAMETER_TYPE_SRV } else { D3D12_ROOT_PARAMETER_TYPE_CBV },
                                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                                    Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                                        ShaderRegister: register,
                                        RegisterSpace: victory_shader::emit::TABLE_CBV_SPACE,
                                        Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                                    },
                                },
                                ShaderVisibility: m.0,
                            });
                        }
                    }
                    let wider = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
                        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
                        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                                NumParameters: params.len() as u32,
                                pParameters: params.as_ptr(),
                                ..d
                            },
                        },
                    };
                    let mut out: Option<ID3DBlob> = None;
                    D3D12SerializeVersionedRootSignature(&wider, &mut out, None)
                        .with_context(|| format!("root signature {id} with root views"))?;
                    let out = out.context("no root signature")?;
                    let bytes = std::slice::from_raw_parts(out.GetBufferPointer().cast::<u8>(), out.GetBufferSize());
                    let root: ID3D12RootSignature = self.device.CreateRootSignature(0, bytes)?;
                    let places: Vec<(D3D12_SHADER_VISIBILITY, u32, u32)> =
                        most.iter().map(|m| (m.0, m.2, constants(m.0).unwrap_or(0) as u32)).collect();
                    Some((root, places))
                }
            };
            let Some((root, places)) = made else {
                full += 1;
                continue;
            };
            extended += 1;
            if let Some(old) = self.roots.insert(*id, root) {
                self.table_roots.old.push(old);
            }
            for (pipeline, stages) in pipelines {
                let mut binds = Vec::new();
                for (visible, graphics, registers) in stages {
                    let Some(&(_, first, constants)) = places.iter().find(|p| p.0 == *visible) else { continue };
                    for &(register, descriptor, dword) in registers {
                        binds.push(Bind { graphics: *graphics, constants, dword, descriptor, param: first + register });
                    }
                }
                views += binds.len();
                self.table_roots.binds.insert(*pipeline, binds);
            }
        }
        // (A command signature made for a root signature that was replaced: made again.)
        self.signatures.retain(|id, _| {
            !self.frame.signatures.iter().any(|s| s.id == *id && s.root != NONE && by_root.contains_key(&s.root))
        });
        if self.table_roots.late.is_empty() {
            for (i, s) in self.frame.submits.iter().enumerate() {
                for (heap, at, slot) in &s.views {
                    let shows = (slot.kind == slot::CBV && slot.described != 0 && slot.res != NONE)
                        .then(|| (slot.res, slot.address()));
                    self.table_roots.late.entry((*heap, *at)).or_default().push((i as u32, shows));
                }
            }
        }
        if self.table_roots.zeros.is_none() {
            let zeros = self.worker_buffer(64 << 10)?;
            // SAFETY: a live buffer.
            let va = unsafe { zeros.GetGPUVirtualAddress() };
            self.table_roots.zeros = Some((zeros, va));
        }
        self.note(format!(
            "constants as root views (form {form}): {extended} root signatures given root views, {full} left as recorded (no \
             room, or no user data to find the tables by), {} pipelines with {views} root views to bind",
            self.table_roots.binds.len()
        ));
        Ok(())
    }

    /// Pipelines that could not be made with the folder's shaders run the recorded ones: no
    /// root views are bound for them.
    pub(super) fn root_views_kept(&mut self, recorded: &[u32]) {
        for id in recorded {
            self.table_roots.binds.remove(id);
        }
    }

    /// A buffer of `bytes` zeros in the card's memory.
    fn worker_buffer(&self, bytes: u64) -> Result<ID3D12Resource> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation; a committed buffer comes zeroed.
        unsafe {
            self.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut made,
            )?;
        }
        made.context("no buffer of zeros")
    }

    /// What the constant buffer view in `slot` of `heap` shows in submission `submit`: the host
    /// address, if it is one of a resource of the replay.
    fn constant_shown(&self, heap: u32, at: u32, submit: usize) -> Option<u64> {
        let shows = match self.table_roots.late.get(&(heap, at)) {
            Some(written) if written.first().is_some_and(|w| w.0 as usize <= submit) => {
                let after = written.partition_point(|w| w.0 as usize <= submit);
                written[after - 1].1
            }
            _ => {
                let h = self.frame.descriptor_heaps.iter().find(|h| h.id == heap)?;
                let after = h.runs.partition_point(|r| r.0 <= at);
                let (first, count, slot) = h.runs.get(after.checked_sub(1)?)?;
                (at - first < *count && slot.kind == slot::CBV && slot.described != 0 && slot.res != NONE)
                    .then(|| (slot.res, slot.address()))
            }
        };
        let (res, offset) = shows?;
        Some(self.objects.get(&res)?.va + offset)
    }

    /// In front of a command that runs `state`'s pipeline: its root views bound.
    ///
    /// # Safety
    /// `list` is open, with the pipeline's root signature set.
    pub(super) unsafe fn bind_table_roots(&self, list: &ID3D12GraphicsCommandList, state: &RootState, submit: usize) {
        let Some(binds) = self.table_roots.binds.get(&state.pso) else {
            return;
        };
        let raw = self.table_roots.raw;
        let (mut bound, mut missing) = self.table_roots.bound.get();
        for b in binds {
            let base = state.constants.get(&(b.graphics, b.constants)).and_then(|v| v.get(b.dword as usize)).copied();
            let shown = base.and_then(|base| self.constant_shown(state.heap, base / 32 + b.descriptor, submit));
            bound += 1;
            missing += u64::from(shown.is_none());
            let Some(va) = shown.or(self.table_roots.zeros.as_ref().map(|z| z.1)) else {
                continue;
            };
            // SAFETY: the caller's; the address is in a resource of the replay.
            unsafe {
                match (b.graphics, raw) {
                    (true, false) => list.SetGraphicsRootConstantBufferView(b.param, va),
                    (true, true) => list.SetGraphicsRootShaderResourceView(b.param, va),
                    (false, false) => list.SetComputeRootConstantBufferView(b.param, va),
                    (false, true) => list.SetComputeRootShaderResourceView(b.param, va),
                }
            }
        }
        self.table_roots.bound.set((bound, missing));
    }
}

/// What a list has bound that the root views go by.
#[derive(Default)]
pub(super) struct RootState {
    pso: u32,
    heap: u32,
    constants: HashMap<(bool, u32), Vec<u32>>,
}

impl RootState {
    /// Takes in a command of the list.
    pub(super) fn see(&mut self, c: &Cmd) {
        match c {
            Cmd::Pipeline { pso } => self.pso = *pso,
            Cmd::Heaps { heaps } => self.heap = heaps.first().copied().unwrap_or(NONE),
            Cmd::RootSignature { graphics, .. } => self.constants.retain(|k, _| k.0 != *graphics),
            Cmd::Constants { graphics, param, offset, values } => {
                let all = self.constants.entry((*graphics, *param)).or_default();
                let end = *offset as usize + values.len();
                if all.len() < end {
                    all.resize(end, 0);
                }
                all[*offset as usize..end].copy_from_slice(values);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shader's registers come out of its line as register, descriptor and the dword of its
    /// table's base; shaders without one are left out; a line whose registers are not in order
    /// is refused.
    #[test]
    fn registers_are_read_from_the_table_of_shaders() {
        let text = "#form\t2\nhash\tstage\tuser_dwords\troot_cbvs\troot_srvs\troot_uavs\ttable_cbvs_declared\ttables_declared\troot\theap\n\
                    0123456789abcdef\tpixel\t8\t0\t0\t0\t2\t1\t0:3:0:480:2;1:3:5:64:2\t\n\
                    fedcba9876543210\tcompute\t4\t0\t1\t0\t0\t1\t\t\n";
        let (form, by_hash) = parse(text).unwrap();
        assert_eq!(form, 2);
        assert_eq!(by_hash.len(), 1);
        assert_eq!(by_hash["0123456789abcdef"], [(0, 0, 2), (1, 5, 2)]);
        assert!(parse("a\tpixel\t8\t0\t0\t0\t2\t1\t1:3:0:480:2\t\n").is_none());
        assert!(parse("hash\tstage\n").is_none());
    }

    /// A list's root constants are kept by side and parameter, and gone when that side's root
    /// signature is set.
    #[test]
    fn a_lists_user_data_is_followed() {
        let mut state = RootState::default();
        state.see(&Cmd::Pipeline { pso: 7 });
        state.see(&Cmd::Heaps { heaps: vec![3, 4] });
        state.see(&Cmd::Constants { graphics: true, param: 1, offset: 2, values: vec![64, 96] });
        state.see(&Cmd::Constants { graphics: false, param: 1, offset: 0, values: vec![5] });
        assert_eq!((state.pso, state.heap), (7, 3));
        assert_eq!(state.constants[&(true, 1)], [0, 0, 64, 96]);
        state.see(&Cmd::RootSignature { graphics: true, root: 9 });
        assert!(!state.constants.contains_key(&(true, 1)));
        assert_eq!(state.constants[&(false, 1)], [5]);
    }
}
