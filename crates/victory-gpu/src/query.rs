//! Query heaps. Nothing runs on a GPU yet, so no query ever produces a
//! result; the heap only remembers its description.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::object::{self, E_INVALIDARG, HRESULT, Iid, Object, QUERY_HEAP, Table, This, guid};
use crate::resource::PAGEABLE_IIDS;

const HEAP_IIDS: [Iid; 4] = [
    guid(
        0x0d9658ae,
        0xed45,
        0x469e,
        [0xa6, 0x1d, 0x97, 0x0e, 0xc5, 0x83, 0xca, 0xb4],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Desc {
    kind: u32,
    count: u32,
    nodes: u32,
}

#[repr(C)]
struct Heap {
    object: Object,
    desc: Desc,
    /// The host's heap of the same queries ([`host_on`]), made at the first
    /// query begun.
    #[cfg(windows)]
    host: std::sync::OnceLock<Option<windows::Win32::Graphics::Direct3D12::ID3D12QueryHeap>>,
}

/// Device method.
pub(crate) extern "system" fn create(
    _: This,
    desc: *const Desc,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(&desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    tracing::debug!(?desc, "query heap");
    let heap = Box::new(Heap {
        object: Object::new(&FUNCTIONS),
        desc,
        #[cfg(windows)]
        host: std::sync::OnceLock::new(),
    });
    object::hand_out(QUERY_HEAP, heap, iid, &HEAP_IIDS, out)
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    object::answer(
        QUERY_HEAP,
        iid,
        object::is(iid, &HEAP_IIDS).then_some(this),
        out,
    )
}
extern "system" fn release(this: This) -> u32 {
    object::release_boxed::<Heap>(this)
}

/// `VICTORY_HOST_QUERIES=1` (P10, `re_notes/pipelines.md`): the title's
/// occlusion queries run on the card. Its heap of type 0 gets a host heap
/// of the same count, `BeginQuery`/`EndQuery` are recorded on the host list
/// at their place among the draws, and `ResolveQueryData` resolves into a
/// host read-back buffer whose bytes go into the title's read-back buffer
/// once the list has run. The title reads them two frames after the
/// resolve without waiting (four rotating sets, `+0x2483f40`), for its
/// tracked points (`+0x5049390`: sample counts; visible above 10 samples,
/// `+0x1a0d910`). Off: every occlusion query says a million samples passed,
/// so every tracked point is visible, as before. Timestamps are left as
/// they are (no query heap: bottom-of-pipe writes, `crate::queue::Written`).
#[cfg(windows)]
pub(crate) fn host_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HOST_QUERIES").is_some_and(|v| v == "1"))
}

/// Since the start: queries begun and ended on host lists, ends whose
/// begin was not on the same host list (left out: a list cut at a wait
/// between them), begins ended for the title when their host list closed,
/// queries resolved through the host, and resolves left to the stand-in
/// values (no host heap, a range past the heap, no read-back buffer).
#[cfg(windows)]
pub(crate) static COUNTS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

#[cfg(windows)]
const OCCLUSION_HEAP: u32 = 0;
/// Query types the host's occlusion heap takes (occlusion, binary).
#[cfg(windows)]
const OCCLUSION_TYPES: [u32; 2] = [0, 1];

/// The host heap of the title's heap `this`, if it is an occlusion heap and
/// one could be made.
#[cfg(windows)]
fn host_heap<'a>(this: This) -> Option<&'a windows::Win32::Graphics::Direct3D12::ID3D12QueryHeap> {
    use windows::Win32::Graphics::Direct3D12::*;
    if this.is_null() {
        return None;
    }
    // SAFETY: the title passes one of our query heaps.
    let heap = unsafe { &*this.cast::<Heap>() };
    if heap.desc.kind != OCCLUSION_HEAP || heap.desc.count == 0 {
        return None;
    }
    heap.host
        .get_or_init(|| {
            let host = crate::host::host()?;
            let desc = D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_OCCLUSION,
                Count: heap.desc.count,
                NodeMask: 0,
            };
            let mut made: Option<ID3D12QueryHeap> = None;
            // SAFETY: a plain creation.
            let done = unsafe { host.device.CreateQueryHeap(&desc, &mut made) };
            if let Err(e) = &done {
                tracing::warn!(count = heap.desc.count, error = %e, "no host occlusion query heap; the title's queries keep the stand-in values");
            }
            done.ok().and(made)
        })
        .as_ref()
}

/// The queries begun on each host list (by its address) and not ended yet:
/// host list, title heap, type, index.
type Open = (usize, usize, u32, u32);
#[cfg(windows)]
static OPEN: std::sync::Mutex<Vec<Open>> = std::sync::Mutex::new(Vec::new());

/// What a begin or end does to the host list.
#[derive(Debug, PartialEq)]
enum Step {
    Record,
    /// A begin of a query open already (D3D12 refuses a second).
    Skip,
    /// An end whose begin is not on this host list.
    Unmatched,
}

fn note(open: &mut Vec<Open>, key: Open, end: bool) -> Step {
    match (end, open.iter().position(|o| *o == key)) {
        (false, Some(_)) => Step::Skip,
        (false, None) => {
            open.push(key);
            Step::Record
        }
        (true, Some(i)) => {
            open.swap_remove(i);
            Step::Record
        }
        (true, None) => Step::Unmatched,
    }
}

/// `BeginQuery` (`end` false) or `EndQuery` of the title's list: recorded on
/// its host list `list` with [`host_on`]; whether it was.
#[cfg(windows)]
pub(crate) fn mark(list: &crate::host::HostList, heap: This, kind: u32, index: u32, end: bool) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    use windows::Win32::Graphics::Direct3D12::D3D12_QUERY_TYPE;
    if !host_on() || !OCCLUSION_TYPES.contains(&kind) {
        return false;
    }
    let Some(host) = host_heap(heap) else { return false };
    // SAFETY: the title passes one of our query heaps.
    if index >= unsafe { (*heap.cast::<Heap>()).desc.count } {
        return false;
    }
    let key = (std::ptr::from_ref(list) as usize, heap as usize, kind, index);
    match note(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()), key, end) {
        Step::Record => {}
        Step::Skip => return true,
        Step::Unmatched => {
            COUNTS[2].fetch_add(1, Relaxed);
            return true;
        }
    }
    // SAFETY: an open list of ours and a live host heap; the index is
    // inside it (checked above).
    unsafe {
        if end {
            list.list.EndQuery(host, D3D12_QUERY_TYPE(kind as i32), index);
        } else {
            list.list.BeginQuery(host, D3D12_QUERY_TYPE(kind as i32), index);
        }
    }
    COUNTS[usize::from(end)].fetch_add(1, Relaxed);
    true
}

/// Host list `list` closes: the queries still open on it are ended there
/// (D3D12 wants both in one list), counted.
#[cfg(windows)]
pub(crate) fn closing(list: &crate::host::HostList) {
    use std::sync::atomic::Ordering::Relaxed;
    use windows::Win32::Graphics::Direct3D12::D3D12_QUERY_TYPE;
    if !host_on() {
        return;
    }
    let at = std::ptr::from_ref(list) as usize;
    let left: Vec<Open> = {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let (left, rest) = open.drain(..).partition(|o| o.0 == at);
        *open = rest;
        left
    };
    for (_, heap, kind, index) in left {
        if let Some(host) = host_heap(heap as This) {
            // SAFETY: as in `mark`.
            unsafe { list.list.EndQuery(host, D3D12_QUERY_TYPE(kind as i32), index) };
            COUNTS[3].fetch_add(1, Relaxed);
        }
    }
}

/// `ResolveQueryData` of occlusion queries with [`host_on`]: resolved on
/// the host into a read-back buffer that goes to `data` (the title's
/// read-back memory at the offset) once the list has run. Whether it was;
/// if not, the caller writes the stand-in values.
#[cfg(windows)]
pub(crate) fn resolve(list: &crate::host::HostList, heap: This, kind: u32, first: u32, count: u32, data: *mut u8) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    use windows::Win32::Graphics::Direct3D12::D3D12_QUERY_TYPE;
    if !host_on() || !OCCLUSION_TYPES.contains(&kind) || count == 0 {
        return false;
    }
    let refused = || {
        COUNTS[5].fetch_add(1, Relaxed);
        false
    };
    let Some(host_heap) = host_heap(heap) else { return refused() };
    // SAFETY: the title passes one of our query heaps.
    let size = unsafe { (*heap.cast::<Heap>()).desc.count };
    if first.checked_add(count).is_none_or(|end| end > size) {
        return refused();
    }
    let bytes = u64::from(count) * 8;
    let Some(host) = crate::host::host() else { return refused() };
    let Some(buffer) = host.read_back_buffer(bytes) else { return refused() };
    // SAFETY: an open list, a live heap and our buffer (in the copy
    // destination state it was made in, as a resolve wants), which the list
    // keeps until it is reset; the range is inside the heap (checked).
    unsafe {
        list.list.ResolveQueryData(host_heap, D3D12_QUERY_TYPE(kind as i32), first, count, &buffer, 0);
    }
    list.defer_read_back(buffer, data, [bytes as usize, 1, bytes as usize]);
    COUNTS[4].fetch_add(u64::from(count), Relaxed);
    true
}

/// The counts of [`COUNTS`] for the five-second report.
#[cfg(windows)]
pub(crate) fn report() {
    use std::sync::atomic::Ordering::Relaxed;
    if !host_on() {
        return;
    }
    let [begun, ended, unmatched, closed, resolved, refused] = std::array::from_fn(|i| COUNTS[i].load(Relaxed));
    tracing::info!(
        "host occlusion queries since the start: {begun} begun, {ended} ended, {unmatched} ends without their begin on \
         that host list, {closed} ended as their list closed; {resolved} resolved through the host, {refused} resolves \
         left to the stand-in values (VICTORY_HOST_QUERIES=1)"
    );
}

/// IUnknown 3, object 4, device child 1.
static FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<QUERY_HEAP, 24>());
    f[0] = query as *const ();
    f[2] = release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    Table(f)
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{E_NOINTERFACE, E_POINTER, S_FALSE, S_OK, slot};

    /// A begin is recorded once, its end on the same host list closes it,
    /// an end with no begin there is left out.
    #[test]
    fn begins_and_ends_pair_on_one_host_list() {
        let mut open = Vec::new();
        let q = |list, index| (list, 0x1000, 0, index);
        assert_eq!(note(&mut open, q(1, 3), false), Step::Record);
        assert_eq!(note(&mut open, q(1, 3), false), Step::Skip);
        assert_eq!(note(&mut open, q(2, 3), true), Step::Unmatched);
        assert_eq!(note(&mut open, q(1, 4), true), Step::Unmatched);
        assert_eq!(note(&mut open, q(1, 3), true), Step::Record);
        assert!(open.is_empty());
        assert_eq!(note(&mut open, q(1, 3), true), Step::Unmatched);
    }

    /// Without a host device no query reaches a host list and no host heap
    /// is made: the stand-in values stay.
    #[cfg(windows)]
    #[test]
    fn without_a_host_nothing_is_made() {
        let desc = Desc { kind: 0, count: 4, nodes: 0 };
        let mut heap = std::ptr::null();
        assert_eq!(create(std::ptr::null(), &desc, &HEAP_IIDS[0], &mut heap), S_OK);
        if crate::host::host().is_none() {
            assert!(host_heap(heap).is_none());
        }
        let timestamps = Desc { kind: 1, count: 4, nodes: 0 };
        let mut other = std::ptr::null();
        assert_eq!(create(std::ptr::null(), &timestamps, &HEAP_IIDS[0], &mut other), S_OK);
        assert!(host_heap(other).is_none(), "only occlusion heaps get a host heap");
        let release = slot::<extern "system" fn(This) -> u32>(heap, 0x10);
        assert_eq!(release(heap), 0);
        assert_eq!(release(other), 0);
    }

    /// On the card: the host heap made for a title occlusion heap takes a
    /// begin and an end, and resolves 8 bytes a query into a read-back
    /// buffer of `read_back_buffer`; with nothing drawn between, 0 samples
    /// (a tracked point the title then takes as hidden).
    #[cfg(windows)]
    #[test]
    fn on_the_card_a_query_with_nothing_drawn_resolves_to_zero() {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
        use windows::core::Interface;
        let Some(host) = crate::host::host() else { return };
        let desc = Desc { kind: 0, count: 4, nodes: 0 };
        let mut heap = std::ptr::null();
        assert_eq!(create(std::ptr::null(), &desc, &HEAP_IIDS[0], &mut heap), S_OK);
        let on_host = host_heap(heap).expect("a host occlusion heap");
        // SAFETY: plain creations and one recording on objects made here.
        unsafe {
            let queue: ID3D12CommandQueue = host
                .device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let back = host.read_back_buffer(32).expect("a read-back buffer");
            let mapped = || {
                let mut data = std::ptr::null_mut();
                back.Map(0, None, Some(&mut data)).unwrap();
                let v = data.cast::<[u64; 4]>().read();
                back.Unmap(0, None);
                v
            };
            for i in 0..4u32 {
                list.BeginQuery(on_host, D3D12_QUERY_TYPE_OCCLUSION, i);
                list.EndQuery(on_host, D3D12_QUERY_TYPE_OCCLUSION, i);
            }
            list.ResolveQueryData(on_host, D3D12_QUERY_TYPE_OCCLUSION, 0, 4, &back, 0);
            list.Close().unwrap();
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            queue.Signal(&fence, 1).unwrap();
            let event = CreateEventW(None, false, false, None).unwrap();
            fence.SetEventOnCompletion(1, event).unwrap();
            WaitForSingleObject(event, 10_000);
            let _ = CloseHandle(event);
            assert_eq!(fence.GetCompletedValue(), 1);
            assert_eq!(mapped(), [0; 4]);
        }
        let release = slot::<extern "system" fn(This) -> u32>(heap, 0x10);
        assert_eq!(release(heap), 0);
    }

    #[test]
    fn null_descriptions_are_rejected() {
        let mut heap = std::ptr::null();
        assert_eq!(
            create(std::ptr::null(), std::ptr::null(), &HEAP_IIDS[0], &mut heap),
            E_INVALIDARG
        );
        assert!(heap.is_null());
        // The description is checked first: a probe with no room for the
        // heap fails on it rather than answering S_FALSE.
        assert_eq!(
            create(
                std::ptr::null(),
                std::ptr::null(),
                &HEAP_IIDS[0],
                std::ptr::null_mut()
            ),
            E_INVALIDARG
        );
    }

    #[test]
    fn creation_without_an_out_pointer_only_probes() {
        let desc = Desc {
            kind: 1, // timestamps
            count: 64,
            nodes: 0,
        };
        // A known interface with no out pointer asks whether creation would
        // succeed; the heap is dropped instead of handed out.
        assert_eq!(
            create(std::ptr::null(), &desc, &HEAP_IIDS[0], std::ptr::null_mut()),
            S_FALSE
        );
        // A null interface id is tolerated: no interface, no heap.
        let mut heap = std::ptr::null();
        assert_eq!(
            create(std::ptr::null(), &desc, std::ptr::null(), &mut heap),
            E_NOINTERFACE
        );
        assert!(heap.is_null());
    }

    #[test]
    fn heaps_answer_their_interfaces_and_count_references() {
        let desc = Desc {
            kind: 0, // occlusion
            count: 8,
            nodes: 0,
        };
        let null = std::ptr::null();
        let mut heap = null;
        assert_eq!(create(null, &desc, &HEAP_IIDS[0], &mut heap), S_OK);
        assert!(!heap.is_null());
        let query = slot::<extern "system" fn(This, *const Iid, *mut This) -> HRESULT>(heap, 0x0);
        // Every interface the heap answers to hands out the same object.
        for iid in &HEAP_IIDS {
            let mut out = null;
            assert_eq!(query(heap, iid, &mut out), S_OK);
            assert_eq!(out as usize, heap as usize);
        }
        // An unknown interface writes null behind and reports it missing.
        let unknown = [0u8; 16];
        let mut out = heap;
        assert_eq!(query(heap, &unknown, &mut out), E_NOINTERFACE);
        assert!(out.is_null());
        // A null interface id is tolerated rather than matched.
        let mut out = heap;
        assert_eq!(query(heap, std::ptr::null(), &mut out), E_NOINTERFACE);
        assert!(out.is_null());
        // No room for the answer is a pointer error.
        assert_eq!(query(heap, &unknown, std::ptr::null_mut()), E_POINTER);
        // References: one from creation, four from the queries, one added;
        // each release hands back what is left, the last frees the heap.
        assert_eq!(slot::<extern "system" fn(This) -> u32>(heap, 0x8)(heap), 6);
        let release = slot::<extern "system" fn(This) -> u32>(heap, 0x10);
        for left in [5, 4, 3, 2, 1, 0] {
            assert_eq!(release(heap), left);
        }
    }
}
