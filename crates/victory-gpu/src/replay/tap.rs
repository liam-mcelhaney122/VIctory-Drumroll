//! Host calls on one D3D12 list written down for the oracle of stage C0
//! (`crate::list::oracle`): the list's object gets a method table of its own
//! (`super::hook`, as the recorder does), whose methods, while the list is
//! armed for a case, encode each call as words (method slot, then its
//! arguments, with what names an object marked as such) and pass it on.
//! Off unless a case arms a list; a list once given the table keeps it
//! (through its resets, as the recorder's do), and its calls cost one load
//! of a flag while it is not armed.
//!
//! What is encoded: the methods below. Calls of any other method are not
//! seen (the list's own method runs, nothing is written down): among them
//! `ResolveSubresourceRegion`, `SetSamplePositions`, `ExecuteBundle`,
//! `SetPredication`, render passes, ray tracing.

use std::ffi::c_void;
use std::mem::transmute_copy;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{BOOL, HRESULT, Interface};

use super::hook::{self, orig};
use crate::list::oracle::{Call, Case};
use crate::list::forms::Side;

type Ptr = *mut c_void;

/// What a list's table holds besides its methods: the case it is armed for.
struct Tap {
    armed: AtomicBool,
    to: Mutex<Option<(Arc<Case>, Side)>>,
}

/// The slot of a method in its table.
macro_rules! slot {
    ($vtbl:ident . $name:ident) => {
        (std::mem::offset_of!($vtbl, $name) / 8) as u16
    };
}

/// A call being encoded.
pub(crate) struct Enc(Call);

impl Enc {
    fn v(&mut self, value: u64) {
        self.0.words.push(value);
    }
    /// A word that names something (an object, an address, a descriptor):
    /// compared by what it names (`oracle`).
    fn id(&mut self, value: u64) {
        let at = self.0.words.len();
        if at < 64 {
            self.0.ids |= 1 << at;
        }
        self.0.words.push(value);
    }
    fn ptr<T>(&mut self, p: &T) {
        // SAFETY: an interface pointer field (`ManuallyDrop<Option<_>>`), read as its address.
        self.id(unsafe { transmute_copy::<T, usize>(p) } as u64);
    }
    fn f(&mut self, value: f32) {
        self.v(u64::from(value.to_bits()));
    }
    /// Marks that a pointer argument was null.
    fn none(&mut self) {
        self.v(u64::MAX);
    }
}

/// Writes down a call of method `slot` on `this` with `encode`, if the list
/// is armed.
///
/// # Safety
/// `this` points at one of our tables (it is called from them).
unsafe fn note(this: Ptr, slot: u16, encode: impl FnOnce(&mut Enc)) {
    // SAFETY: the caller's.
    let tap = unsafe { hook::state::<Tap>(this) };
    if !tap.armed.load(Ordering::Acquire) {
        return;
    }
    let Some((case, side)) = tap.to.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    let mut e = Enc(Call { slot, words: Vec::with_capacity(8), ids: 0, own: None });
    encode(&mut e);
    crate::list::oracle::apply(this as usize, &mut e.0);
    case.host(side, e.0);
}

/// Makes a method of the table: `$f` encodes its call, then the list's own
/// method runs.
macro_rules! tapped {
    ($fname:ident, $vtbl:ident . $method:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?, |$e:ident| $body:block) => {
        unsafe extern "system" fn $fname(this: Ptr $(, $a: $t)*) $(-> $r)? {
            // SAFETY: the caller's arguments, read as the method's are, then
            // passed on.
            unsafe {
                note(this, slot!($vtbl.$method), |$e| $body);
                (orig::<$vtbl>(this).$method)(this $(, $a)*)
            }
        }
    };
}

tapped!(draw, ID3D12GraphicsCommandList_Vtbl.DrawInstanced, (a: u32, b: u32, c: u32, d: u32), |e| {
    [a, b, c, d].into_iter().for_each(|x| e.v(u64::from(x)));
});
tapped!(draw_indexed, ID3D12GraphicsCommandList_Vtbl.DrawIndexedInstanced, (a: u32, b: u32, c: u32, d: i32, f: u32), |e| {
    [a, b, c, d as u32, f].into_iter().for_each(|x| e.v(u64::from(x)));
});
tapped!(dispatch, ID3D12GraphicsCommandList_Vtbl.Dispatch, (x: u32, y: u32, z: u32), |e| {
    [x, y, z].into_iter().for_each(|v| e.v(u64::from(v)));
});
tapped!(dispatch_mesh, ID3D12GraphicsCommandList6_Vtbl.DispatchMesh, (x: u32, y: u32, z: u32), |e| {
    [x, y, z].into_iter().for_each(|v| e.v(u64::from(v)));
});
tapped!(copy_buffer, ID3D12GraphicsCommandList_Vtbl.CopyBufferRegion, (dst: Ptr, dst_at: u64, src: Ptr, src_at: u64, len: u64), |e| {
    e.id(dst as u64);
    e.v(dst_at);
    e.id(src as u64);
    e.v(src_at);
    e.v(len);
});

/// A copy location.
unsafe fn location(e: &mut Enc, l: *const D3D12_TEXTURE_COPY_LOCATION) {
    // SAFETY: the caller's: a location or null.
    let Some(l) = (unsafe { l.as_ref() }) else { return e.none() };
    e.ptr(&l.pResource);
    e.v(l.Type.0 as u64);
    // SAFETY: the member `Type` names.
    unsafe {
        if l.Type == D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT {
            let p = &l.Anonymous.PlacedFootprint;
            e.v(p.Offset);
            let f = &p.Footprint;
            [f.Format.0 as u32, f.Width, f.Height, f.Depth, f.RowPitch].into_iter().for_each(|x| e.v(u64::from(x)));
        } else {
            e.v(u64::from(l.Anonymous.SubresourceIndex));
        }
    }
}

tapped!(copy_texture, ID3D12GraphicsCommandList_Vtbl.CopyTextureRegion,
    (dst: *const D3D12_TEXTURE_COPY_LOCATION, x: u32, y: u32, z: u32, src: *const D3D12_TEXTURE_COPY_LOCATION, part: *const D3D12_BOX), |e| {
    location(e, dst);
    [x, y, z].into_iter().for_each(|v| e.v(u64::from(v)));
    location(e, src);
    match part.as_ref() {
        Some(b) => [b.left, b.top, b.front, b.right, b.bottom, b.back].into_iter().for_each(|v| e.v(u64::from(v))),
        None => e.none(),
    }
});
tapped!(copy_resource, ID3D12GraphicsCommandList_Vtbl.CopyResource, (dst: Ptr, src: Ptr), |e| {
    e.id(dst as u64);
    e.id(src as u64);
});
tapped!(resolve, ID3D12GraphicsCommandList_Vtbl.ResolveSubresource, (dst: Ptr, dst_sub: u32, src: Ptr, src_sub: u32, format: DXGI_FORMAT), |e| {
    e.id(dst as u64);
    e.v(u64::from(dst_sub));
    e.id(src as u64);
    e.v(u64::from(src_sub));
    e.v(format.0 as u64);
});
tapped!(topology, ID3D12GraphicsCommandList_Vtbl.IASetPrimitiveTopology, (kind: D3D_PRIMITIVE_TOPOLOGY), |e| {
    e.v(kind.0 as u64);
});
tapped!(viewports, ID3D12GraphicsCommandList_Vtbl.RSSetViewports, (n: u32, all: *const D3D12_VIEWPORT), |e| {
    e.v(u64::from(n));
    for i in 0..n as usize {
        let v = &*all.add(i);
        [v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth].into_iter().for_each(|x| e.f(x));
    }
});
tapped!(scissors, ID3D12GraphicsCommandList_Vtbl.RSSetScissorRects, (n: u32, all: *const RECT), |e| {
    e.v(u64::from(n));
    for i in 0..n as usize {
        let r = &*all.add(i);
        [r.left, r.top, r.right, r.bottom].into_iter().for_each(|x| e.v(x as u32 as u64));
    }
});
tapped!(blend_factor, ID3D12GraphicsCommandList_Vtbl.OMSetBlendFactor, (factor: *const f32), |e| {
    match factor.cast::<[f32; 4]>().as_ref() {
        Some(f) => f.iter().for_each(|&x| e.f(x)),
        None => e.none(),
    }
});
tapped!(stencil_ref, ID3D12GraphicsCommandList_Vtbl.OMSetStencilRef, (value: u32), |e| {
    e.v(u64::from(value));
});
tapped!(depth_bounds, ID3D12GraphicsCommandList1_Vtbl.OMSetDepthBounds, (min: f32, max: f32), |e| {
    e.f(min);
    e.f(max);
});
tapped!(set_pipeline, ID3D12GraphicsCommandList_Vtbl.SetPipelineState, (pso: Ptr), |e| {
    e.id(pso as u64);
});
tapped!(barrier, ID3D12GraphicsCommandList_Vtbl.ResourceBarrier, (n: u32, all: *const D3D12_RESOURCE_BARRIER), |e| {
    e.v(u64::from(n));
    for i in 0..n as usize {
        let b = &*all.add(i);
        e.v(b.Type.0 as u64);
        e.v(b.Flags.0 as u64);
        match b.Type {
            D3D12_RESOURCE_BARRIER_TYPE_ALIASING => {
                let a = &b.Anonymous.Aliasing;
                e.ptr(&a.pResourceBefore);
                e.ptr(&a.pResourceAfter);
            }
            D3D12_RESOURCE_BARRIER_TYPE_UAV => e.ptr(&b.Anonymous.UAV.pResource),
            _ => {
                let t = &b.Anonymous.Transition;
                e.ptr(&t.pResource);
                e.v(u64::from(t.Subresource));
                e.v(t.StateBefore.0 as u64);
                e.v(t.StateAfter.0 as u64);
            }
        }
    }
});
tapped!(set_heaps, ID3D12GraphicsCommandList_Vtbl.SetDescriptorHeaps, (n: u32, all: *const Ptr), |e| {
    e.v(u64::from(n));
    (0..n as usize).for_each(|i| e.id(*all.add(i) as u64));
});
tapped!(root_compute, ID3D12GraphicsCommandList_Vtbl.SetComputeRootSignature, (root: Ptr), |e| {
    e.id(root as u64);
});
tapped!(root_graphics, ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootSignature, (root: Ptr), |e| {
    e.id(root as u64);
});
tapped!(table_compute, ID3D12GraphicsCommandList_Vtbl.SetComputeRootDescriptorTable, (param: u32, at: D3D12_GPU_DESCRIPTOR_HANDLE), |e| {
    e.v(u64::from(param));
    e.id(at.ptr);
});
tapped!(table_graphics, ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootDescriptorTable, (param: u32, at: D3D12_GPU_DESCRIPTOR_HANDLE), |e| {
    e.v(u64::from(param));
    e.id(at.ptr);
});
tapped!(constant_compute, ID3D12GraphicsCommandList_Vtbl.SetComputeRoot32BitConstant, (param: u32, value: u32, offset: u32), |e| {
    [param, value, offset].into_iter().for_each(|x| e.v(u64::from(x)));
});
tapped!(constant_graphics, ID3D12GraphicsCommandList_Vtbl.SetGraphicsRoot32BitConstant, (param: u32, value: u32, offset: u32), |e| {
    [param, value, offset].into_iter().for_each(|x| e.v(u64::from(x)));
});

/// `n` root constants.
unsafe fn constants(e: &mut Enc, param: u32, n: u32, data: *const c_void, offset: u32) {
    [param, n, offset].into_iter().for_each(|x| e.v(u64::from(x)));
    // SAFETY: the caller's: `n` values, of any alignment.
    (0..n as usize).for_each(|i| e.v(u64::from(unsafe { data.cast::<u32>().add(i).read_unaligned() })));
}

tapped!(constants_compute, ID3D12GraphicsCommandList_Vtbl.SetComputeRoot32BitConstants, (param: u32, n: u32, data: *const c_void, offset: u32), |e| {
    constants(e, param, n, data, offset);
});
tapped!(constants_graphics, ID3D12GraphicsCommandList_Vtbl.SetGraphicsRoot32BitConstants, (param: u32, n: u32, data: *const c_void, offset: u32), |e| {
    constants(e, param, n, data, offset);
});

macro_rules! root_view {
    ($($fname:ident = $method:ident;)*) => {$(
        tapped!($fname, ID3D12GraphicsCommandList_Vtbl.$method, (param: u32, at: u64), |e| {
            e.v(u64::from(param));
            e.id(at);
        });
    )*};
}
root_view! {
    cbv_compute = SetComputeRootConstantBufferView;
    cbv_graphics = SetGraphicsRootConstantBufferView;
    srv_compute = SetComputeRootShaderResourceView;
    srv_graphics = SetGraphicsRootShaderResourceView;
    uav_compute = SetComputeRootUnorderedAccessView;
    uav_graphics = SetGraphicsRootUnorderedAccessView;
}

tapped!(index_buffer, ID3D12GraphicsCommandList_Vtbl.IASetIndexBuffer, (view: *const D3D12_INDEX_BUFFER_VIEW), |e| {
    match view.as_ref() {
        Some(v) => {
            e.id(v.BufferLocation);
            e.v(u64::from(v.SizeInBytes));
            e.v(v.Format.0 as u64);
        }
        None => e.none(),
    }
});
tapped!(vertex_buffers, ID3D12GraphicsCommandList_Vtbl.IASetVertexBuffers, (start: u32, n: u32, views: *const D3D12_VERTEX_BUFFER_VIEW), |e| {
    e.v(u64::from(start));
    e.v(u64::from(n));
    if views.is_null() {
        e.none();
    } else {
        for i in 0..n as usize {
            let v = &*views.add(i);
            e.id(v.BufferLocation);
            e.v(u64::from(v.SizeInBytes));
            e.v(u64::from(v.StrideInBytes));
        }
    }
});
tapped!(targets, ID3D12GraphicsCommandList_Vtbl.OMSetRenderTargets,
    (n: u32, colors: *const D3D12_CPU_DESCRIPTOR_HANDLE, range: BOOL, depth: *const D3D12_CPU_DESCRIPTOR_HANDLE), |e| {
    e.v(u64::from(n));
    e.v(u64::from(range.as_bool()));
    if colors.is_null() {
        e.none();
    } else {
        // (A range is named by its first handle.)
        let named = if range.as_bool() { n.min(1) } else { n };
        (0..named as usize).for_each(|i| e.id((*colors.add(i)).ptr as u64));
    }
    match depth.as_ref() {
        Some(d) => e.id(d.ptr as u64),
        None => e.none(),
    }
});

/// `n` rectangles (none if null).
unsafe fn rects(e: &mut Enc, n: u32, all: *const RECT) {
    e.v(u64::from(n));
    if all.is_null() {
        return e.none();
    }
    for i in 0..n as usize {
        // SAFETY: the caller's: `n` rectangles.
        let r = unsafe { &*all.add(i) };
        [r.left, r.top, r.right, r.bottom].into_iter().for_each(|x| e.v(x as u32 as u64));
    }
}

tapped!(clear_depth, ID3D12GraphicsCommandList_Vtbl.ClearDepthStencilView,
    (view: D3D12_CPU_DESCRIPTOR_HANDLE, flags: D3D12_CLEAR_FLAGS, depth: f32, stencil: u8, n: u32, all: *const RECT), |e| {
    e.id(view.ptr as u64);
    e.v(flags.0 as u64);
    e.f(depth);
    e.v(u64::from(stencil));
    rects(e, n, all);
});
tapped!(clear_target, ID3D12GraphicsCommandList_Vtbl.ClearRenderTargetView,
    (view: D3D12_CPU_DESCRIPTOR_HANDLE, color: *const f32, n: u32, all: *const RECT), |e| {
    e.id(view.ptr as u64);
    match color.cast::<[f32; 4]>().as_ref() {
        Some(c) => c.iter().for_each(|&x| e.f(x)),
        None => e.none(),
    }
    rects(e, n, all);
});
tapped!(clear_uav_uint, ID3D12GraphicsCommandList_Vtbl.ClearUnorderedAccessViewUint,
    (gpu: D3D12_GPU_DESCRIPTOR_HANDLE, cpu: D3D12_CPU_DESCRIPTOR_HANDLE, res: Ptr, values: *const u32, n: u32, all: *const RECT), |e| {
    e.id(gpu.ptr);
    e.id(cpu.ptr as u64);
    e.id(res as u64);
    match values.cast::<[u32; 4]>().as_ref() {
        Some(v) => v.iter().for_each(|&x| e.v(u64::from(x))),
        None => e.none(),
    }
    rects(e, n, all);
});
tapped!(clear_uav_float, ID3D12GraphicsCommandList_Vtbl.ClearUnorderedAccessViewFloat,
    (gpu: D3D12_GPU_DESCRIPTOR_HANDLE, cpu: D3D12_CPU_DESCRIPTOR_HANDLE, res: Ptr, values: *const f32, n: u32, all: *const RECT), |e| {
    e.id(gpu.ptr);
    e.id(cpu.ptr as u64);
    e.id(res as u64);
    match values.cast::<[f32; 4]>().as_ref() {
        Some(v) => v.iter().for_each(|&x| e.f(x)),
        None => e.none(),
    }
    rects(e, n, all);
});
tapped!(discard, ID3D12GraphicsCommandList_Vtbl.DiscardResource, (res: Ptr, region: *const D3D12_DISCARD_REGION), |e| {
    e.id(res as u64);
    match region.as_ref() {
        Some(r) => {
            e.v(u64::from(r.FirstSubresource));
            e.v(u64::from(r.NumSubresources));
            rects(e, r.NumRects, r.pRects);
        }
        None => e.none(),
    }
});
tapped!(begin_query, ID3D12GraphicsCommandList_Vtbl.BeginQuery, (heap: Ptr, kind: D3D12_QUERY_TYPE, index: u32), |e| {
    e.id(heap as u64);
    e.v(kind.0 as u64);
    e.v(u64::from(index));
});
tapped!(end_query, ID3D12GraphicsCommandList_Vtbl.EndQuery, (heap: Ptr, kind: D3D12_QUERY_TYPE, index: u32), |e| {
    e.id(heap as u64);
    e.v(kind.0 as u64);
    e.v(u64::from(index));
});
tapped!(resolve_query, ID3D12GraphicsCommandList_Vtbl.ResolveQueryData,
    (heap: Ptr, kind: D3D12_QUERY_TYPE, first: u32, count: u32, dst: Ptr, at: u64), |e| {
    e.id(heap as u64);
    e.v(kind.0 as u64);
    e.v(u64::from(first));
    e.v(u64::from(count));
    e.id(dst as u64);
    e.v(at);
});
tapped!(indirect, ID3D12GraphicsCommandList_Vtbl.ExecuteIndirect,
    (signature: Ptr, most: u32, args: Ptr, at: u64, count: Ptr, count_at: u64), |e| {
    e.id(signature as u64);
    e.v(u64::from(most));
    e.id(args as u64);
    e.v(at);
    e.id(count as u64);
    e.v(count_at);
});
tapped!(write_immediate, ID3D12GraphicsCommandList2_Vtbl.WriteBufferImmediate,
    (n: u32, all: *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER, modes: *const D3D12_WRITEBUFFERIMMEDIATE_MODE), |e| {
    e.v(u64::from(n));
    for i in 0..n as usize {
        let p = &*all.add(i);
        e.id(p.Dest);
        e.v(u64::from(p.Value));
        e.v(if modes.is_null() { u64::MAX } else { (*modes.add(i)).0 as u64 });
    }
});

/// A reset gives the list's table pointer anew (the recorder found so):
/// ours again after it.
unsafe extern "system" fn reset(this: Ptr, allocator: Ptr, pso: Ptr) -> HRESULT {
    // SAFETY: the caller's arguments, passed on; the table it had was ours.
    unsafe {
        let table = hook::table(this);
        let hr = (orig::<ID3D12GraphicsCommandList_Vtbl>(this).Reset)(this, allocator, pso);
        hook::again(this, table, patch);
        hr
    }
}

/// The methods of the table, and their names (for the oracle's report).
macro_rules! methods {
    ($($vtbl:ident . $method:ident = $fname:ident;)*) => {
        fn patch(t: &mut [usize; hook::SLOTS]) {
            $(t[slot!($vtbl.$method) as usize] = $fname as *const () as usize;)*
            t[slot!(ID3D12GraphicsCommandList_Vtbl.Reset) as usize] = reset as *const () as usize;
        }
        /// The name of the D3D12 method in `slot`.
        pub(crate) fn name(slot: u16) -> &'static str {
            $(if slot == slot!($vtbl.$method) { return stringify!($method); })*
            "a method not seen"
        }
    };
}
methods! {
    ID3D12GraphicsCommandList_Vtbl.DrawInstanced = draw;
    ID3D12GraphicsCommandList_Vtbl.DrawIndexedInstanced = draw_indexed;
    ID3D12GraphicsCommandList_Vtbl.Dispatch = dispatch;
    ID3D12GraphicsCommandList6_Vtbl.DispatchMesh = dispatch_mesh;
    ID3D12GraphicsCommandList_Vtbl.CopyBufferRegion = copy_buffer;
    ID3D12GraphicsCommandList_Vtbl.CopyTextureRegion = copy_texture;
    ID3D12GraphicsCommandList_Vtbl.CopyResource = copy_resource;
    ID3D12GraphicsCommandList_Vtbl.ResolveSubresource = resolve;
    ID3D12GraphicsCommandList_Vtbl.IASetPrimitiveTopology = topology;
    ID3D12GraphicsCommandList_Vtbl.RSSetViewports = viewports;
    ID3D12GraphicsCommandList_Vtbl.RSSetScissorRects = scissors;
    ID3D12GraphicsCommandList_Vtbl.OMSetBlendFactor = blend_factor;
    ID3D12GraphicsCommandList_Vtbl.OMSetStencilRef = stencil_ref;
    ID3D12GraphicsCommandList1_Vtbl.OMSetDepthBounds = depth_bounds;
    ID3D12GraphicsCommandList_Vtbl.SetPipelineState = set_pipeline;
    ID3D12GraphicsCommandList_Vtbl.ResourceBarrier = barrier;
    ID3D12GraphicsCommandList_Vtbl.SetDescriptorHeaps = set_heaps;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRootSignature = root_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootSignature = root_graphics;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRootDescriptorTable = table_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootDescriptorTable = table_graphics;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRoot32BitConstant = constant_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRoot32BitConstant = constant_graphics;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRoot32BitConstants = constants_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRoot32BitConstants = constants_graphics;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRootConstantBufferView = cbv_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootConstantBufferView = cbv_graphics;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRootShaderResourceView = srv_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootShaderResourceView = srv_graphics;
    ID3D12GraphicsCommandList_Vtbl.SetComputeRootUnorderedAccessView = uav_compute;
    ID3D12GraphicsCommandList_Vtbl.SetGraphicsRootUnorderedAccessView = uav_graphics;
    ID3D12GraphicsCommandList_Vtbl.IASetIndexBuffer = index_buffer;
    ID3D12GraphicsCommandList_Vtbl.IASetVertexBuffers = vertex_buffers;
    ID3D12GraphicsCommandList_Vtbl.OMSetRenderTargets = targets;
    ID3D12GraphicsCommandList_Vtbl.ClearDepthStencilView = clear_depth;
    ID3D12GraphicsCommandList_Vtbl.ClearRenderTargetView = clear_target;
    ID3D12GraphicsCommandList_Vtbl.ClearUnorderedAccessViewUint = clear_uav_uint;
    ID3D12GraphicsCommandList_Vtbl.ClearUnorderedAccessViewFloat = clear_uav_float;
    ID3D12GraphicsCommandList_Vtbl.DiscardResource = discard;
    ID3D12GraphicsCommandList_Vtbl.BeginQuery = begin_query;
    ID3D12GraphicsCommandList_Vtbl.EndQuery = end_query;
    ID3D12GraphicsCommandList_Vtbl.ResolveQueryData = resolve_query;
    ID3D12GraphicsCommandList_Vtbl.ExecuteIndirect = indirect;
    ID3D12GraphicsCommandList2_Vtbl.WriteBufferImmediate = write_immediate;
}

/// Whether the host's lists answer every interface the layer uses with the
/// same object (then one table sees every call), checked on the first list.
fn one_object(list: &ID3D12GraphicsCommandList) -> bool {
    static ONE: OnceLock<bool> = OnceLock::new();
    *ONE.get_or_init(|| {
        let p = list.as_raw();
        let same = [
            list.cast::<ID3D12GraphicsCommandList1>().ok().map(|q| q.as_raw()),
            list.cast::<ID3D12GraphicsCommandList2>().ok().map(|q| q.as_raw()),
            list.cast::<ID3D12GraphicsCommandList4>().ok().map(|q| q.as_raw()),
            list.cast::<ID3D12GraphicsCommandList6>().ok().map(|q| q.as_raw()),
        ]
        .iter()
        .all(|q| q.is_none_or(|q| q == p));
        if !same {
            tracing::warn!("the host's lists answer their newer interfaces with other objects: the oracle cannot see every call and stays off");
        }
        same
    })
}

/// Arms host list `list` (its D3D12 object) for `case`'s `side`: from now
/// on its calls go to the case. False if it cannot be (another table than
/// ours is there, the recorder's for one).
pub(crate) fn arm(list: &ID3D12GraphicsCommandList, case: &Arc<Case>, side: Side) -> bool {
    let p = list.as_raw();
    if crate::replay::record::on() || !one_object(list) {
        return false;
    }
    // SAFETY: a live list of ours, recorded by this thread only.
    unsafe {
        if !hook::ours(p) {
            let tap: &'static Tap = Box::leak(Box::new(Tap { armed: AtomicBool::new(false), to: Mutex::new(None) }));
            if !hook::install(p, std::ptr::from_ref(tap).cast(), patch) {
                return false;
            }
        }
        let tap = hook::state::<Tap>(p);
        *tap.to.lock().unwrap_or_else(|e| e.into_inner()) = Some((case.clone(), side));
        tap.armed.store(true, Ordering::Release);
    }
    crate::list::oracle::naming_begins();
    true
}

/// Our own work on `list` that records no call (`oracle::told_own`): written
/// down as a call that only carries that mark, if the list is armed.
pub(crate) fn note_own(list: &ID3D12GraphicsCommandList, kind: &'static str, title: u64) {
    let p = list.as_raw();
    // SAFETY: a live list; its state is ours only if its table is.
    unsafe {
        if !hook::ours(p) {
            return;
        }
        let tap = hook::state::<Tap>(p);
        if !tap.armed.load(Ordering::Acquire) {
            return;
        }
        let Some((case, side)) = tap.to.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            return;
        };
        case.host(side, Call { slot: u16::MAX, words: Vec::new(), ids: 0, own: Some((kind, title)) });
    }
}

/// Whether `list` is armed for a case now.
pub(crate) fn armed(list: &ID3D12GraphicsCommandList) -> bool {
    let p = list.as_raw();
    // SAFETY: a live list; its state is ours only if its table is.
    unsafe { hook::ours(p) && hook::state::<Tap>(p).armed.load(Ordering::Acquire) }
}

/// The list is armed no more (if it still is for `case`).
pub(crate) fn disarm(list: Ptr, case: &Arc<Case>) {
    // SAFETY: a live list whose table is ours (it was armed).
    unsafe {
        if !hook::ours(list) {
            return;
        }
        let tap = hook::state::<Tap>(list);
        let mut to = tap.to.lock().unwrap_or_else(|e| e.into_inner());
        if to.as_ref().is_some_and(|(c, _)| Arc::ptr_eq(c, case)) {
            tap.armed.store(false, Ordering::Release);
            *to = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A root signature with one root constant and one root shader-resource
    /// view, made on `device`.
    fn root_signature(device: &ID3D12Device) -> ID3D12RootSignature {
        let parameters = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 1 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 2, pParameters: parameters.as_ptr(), ..Default::default() };
        let mut blob = None;
        // SAFETY: a valid description, plain D3D12 object creation.
        unsafe {
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1_0, &mut blob, None).unwrap();
            let blob = blob.unwrap();
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            device.CreateRootSignature(0, bytes).unwrap()
        }
    }

    /// A command signature of one dispatch, and a buffer for its arguments.
    fn indirect_parts(device: &ID3D12Device) -> (ID3D12CommandSignature, ID3D12Resource, ID3D12Resource) {
        let arg = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &arg, NodeMask: 0 };
        let buffer = || {
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let resource = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 256,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut out: Option<ID3D12Resource> = None;
            // SAFETY: a valid buffer description.
            unsafe {
                device
                    .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &resource, D3D12_RESOURCE_STATE_COMMON, None, &mut out)
                    .unwrap();
            }
            out.unwrap()
        };
        let mut sig: Option<ID3D12CommandSignature> = None;
        // SAFETY: a valid single-argument command signature description.
        unsafe { device.CreateCommandSignature(&desc, None::<&ID3D12RootSignature>, &mut sig).unwrap() };
        (sig.unwrap(), buffer(), buffer())
    }

    /// Compute host calls on two lists armed for the two sides of a case:
    /// the same calls compare equal (each side's own argument buffer matched
    /// to the other's), a constant of another value differs, named by the
    /// title's call and the host method.
    #[test]
    fn compute_host_calls_are_written_down_and_compared() {
        use crate::list::oracle::Case;
        let Some(host) = crate::host::host() else { return };
        let root = root_signature(&host.device);
        let (signature, args_a, args_b) = indirect_parts(&host.device);
        for (constant_b, equal) in [(5u32, true), (6, false)] {
            let case = Case::new(2, Some(0x657280), Some(3));
            let (a, b) = (host.new_list().unwrap(), host.new_list().unwrap());
            for (side, list, args, constant) in [(Side::Host, &a, &args_a, 5u32), (Side::Stream, &b, &args_b, constant_b)] {
                assert!(arm(list.list.raw(), &case, side));
                case.title(side, 0, false);
                // SAFETY: open lists, live objects.
                unsafe {
                    let l = list.list.raw();
                    l.SetComputeRootSignature(&root);
                    l.SetComputeRoot32BitConstant(0, constant, 0);
                    l.Dispatch(2, 3, 4);
                }
                case.title(side, 1, false);
                // SAFETY: as above.
                unsafe { list.list.raw().ExecuteIndirect(&signature, 1, args, 0, None, 0) };
                disarm(list.list.raw().as_raw(), &case);
                case.side_done(side, Default::default());
                // SAFETY: an open list of ours.
                unsafe { list.list.raw().Close().unwrap() };
            }
            let (found, calls) = case.found().expect("compared");
            assert_eq!(calls, [4, 4]);
            if equal {
                assert_eq!(found, Vec::<String>::new());
            } else {
                assert_eq!(found.len(), 1, "{found:?}");
                assert!(found[0].contains("SetComputeRoot32BitConstant argument 1 has another value"), "{found:?}");
            }
        }
    }

    /// Each side's own host copies, scratch and views, told to the oracle by
    /// what they stand for, compare equal; untold, they differ (run 8's kinds
    /// "ExecuteIndirect argument 3 has another value", "... names something
    /// else" for root views and target views).
    #[test]
    fn host_words_told_by_their_meaning_compare_by_it() {
        use crate::list::oracle::{Case, name, name_at};
        let Some(host) = crate::host::host() else { return };
        let root = root_signature(&host.device);
        let (signature, args_a, args_b) = indirect_parts(&host.device);
        for told in [true, false] {
            let case = Case::new(0, None, None);
            let (a, b) = (host.new_list().unwrap(), host.new_list().unwrap());
            // The same title call on each side, on that side's own copies:
            // another argument buffer and offset, another root view address.
            for (side, list, args, at, view) in [(Side::Host, &a, &args_a, 0xe0u64, 0x1000u64), (Side::Stream, &b, &args_b, 0x20, 0x2000)] {
                assert!(arm(list.list.raw(), &case, side));
                case.title(side, 0, false);
                // SAFETY: open lists, live objects (the view is not run).
                unsafe {
                    let l = list.list.raw();
                    l.SetComputeRootSignature(&root);
                    let gpu = args.GetGPUVirtualAddress() + view;
                    if told {
                        name(list, gpu, 0x9000_0000, "a root view");
                    }
                    l.SetComputeRootShaderResourceView(1, gpu);
                    if told {
                        name_at(list, args.as_raw() as u64, at, 0x4000_0000, "indirect arguments");
                    }
                    l.ExecuteIndirect(&signature, 1, args, at, None, 0);
                }
                disarm(list.list.raw().as_raw(), &case);
                case.side_done(side, Default::default());
                // SAFETY: an open list of ours.
                unsafe { list.list.raw().Close().unwrap() };
            }
            let (found, _) = case.found().expect("compared");
            assert_eq!(found.is_empty(), told, "{found:?}");
        }
    }
    /// A root signature of four constants, a root unordered-access view and a
    /// table of one raw view, made on `device`.
    fn uav_signature(device: &ID3D12Device) -> ID3D12RootSignature {
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            BaseShaderRegister: 1,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let parameters = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 4 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 3, pParameters: parameters.as_ptr(), ..Default::default() };
        let mut blob = None;
        // SAFETY: a valid description, plain D3D12 object creation.
        unsafe {
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1_0, &mut blob, None).unwrap();
            let blob = blob.unwrap();
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            device.CreateRootSignature(0, bytes).unwrap()
        }
    }

    /// What each side of a case is told for one call of the three mapped
    /// kinds (stage C part 2): a root unordered-access view's host address,
    /// a root view's table slot, and root constants of which word 0 is the
    /// list's own and word 1 the title's.
    #[derive(Clone, Copy)]
    struct Told {
        uav_title: Option<u64>,
        slot_title: Option<u64>,
        own_word: bool,
        title_word: u32,
    }

    /// Records the three calls on both sides, each side on its own host
    /// objects (another buffer, another slot, another own word), and says
    /// what the comparison found.
    fn compared(host_side: Told, stream_side: Told) -> Vec<String> {
        use crate::list::oracle::{Case, name, name_word};
        let Some(host) = crate::host::host() else { return vec!["no host".into()] };
        let root = uav_signature(&host.device);
        let (_, buffer_a, buffer_b) = indirect_parts(&host.device);
        let case = Case::new(0, None, None);
        // Real slots of a shader-visible heap (a table handle the driver
        // cannot place in a bound heap faults while it records).
        // SAFETY: plain object creation and queries.
        let (heap, slots) = unsafe {
            let heap: ID3D12DescriptorHeap = host
                .device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 4,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let start = heap.GetGPUDescriptorHandleForHeapStart().ptr;
            let step = u64::from(host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
            (heap, [start + step, start + 3 * step])
        };
        let (a, b) = (host.new_list().unwrap(), host.new_list().unwrap());
        for (side, list, buffer, slot, own, told) in
            [(Side::Host, &a, &buffer_a, slots[0], 5u32, host_side), (Side::Stream, &b, &buffer_b, slots[1], 9, stream_side)]
        {
            assert!(arm(list.list.raw(), &case, side));
            case.title(side, 0, false);
            // SAFETY: open lists, live objects (nothing is run).
            unsafe {
                let l = list.list.raw();
                l.SetDescriptorHeaps(&[Some(heap.clone())]);
                l.SetComputeRootSignature(&root);
                let gpu = buffer.GetGPUVirtualAddress() + 0x40;
                if let Some(title) = told.uav_title {
                    name(list, gpu, title, "a root unordered-access view");
                }
                l.SetComputeRootUnorderedAccessView(1, gpu);
                if let Some(title) = told.slot_title {
                    name(list, slot, title, "a root unordered-access view's slot");
                }
                l.SetComputeRootDescriptorTable(2, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: slot });
                if told.own_word {
                    name_word(list, 3, "a table's place made for the draw");
                }
                let words = [own, told.title_word];
                l.SetComputeRoot32BitConstants(0, 2, words.as_ptr().cast(), 0);
            }
            disarm(list.list.raw().as_raw(), &case);
            case.side_done(side, Default::default());
            // SAFETY: an open list of ours.
            unsafe { list.list.raw().Close().unwrap() };
        }
        case.found().expect("compared").0
    }

    /// Each mapping compares by what it is told the host word stands for, and
    /// fails on a real difference: another title address behind a root
    /// unordered-access view or a view slot, another title word. Untold, a
    /// first meeting of two host addresses passes whatever they stand for
    /// (the one-to-one matching), and the list's own word differs by value.
    #[test]
    fn root_unordered_views_slots_and_fixed_words_compare_by_their_meaning() {
        if crate::host::host().is_none() {
            return;
        }
        let told = Told { uav_title: Some(0x9000_0000), slot_title: Some(0x77), own_word: true, title_word: 3 };
        assert_eq!(compared(told, told), Vec::<String>::new(), "the same meanings on each side's own objects");
        let kinds = compared(told, Told { uav_title: Some(0x9000_0100), ..told });
        assert!(kinds.iter().any(|k| k.contains("SetComputeRootUnorderedAccessView")), "another title address: {kinds:?}");
        let kinds = compared(told, Told { slot_title: Some(0x78), ..told });
        assert!(kinds.iter().any(|k| k.contains("SetComputeRootDescriptorTable")), "another view behind the slot: {kinds:?}");
        let kinds = compared(told, Told { title_word: 4, ..told });
        assert!(kinds.iter().any(|k| k.contains("SetComputeRoot32BitConstants")), "another title word: {kinds:?}");
        // Untold: the views pass by the first meeting, the own word does not.
        let untold = Told { uav_title: None, slot_title: None, own_word: false, title_word: 3 };
        let kinds = compared(untold, untold);
        assert_eq!(kinds.len(), 1, "{kinds:?}");
        assert!(kinds[0].contains("SetComputeRoot32BitConstants"), "{kinds:?}");
    }
}
