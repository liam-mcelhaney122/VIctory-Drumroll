//! Buffer views made once and copied after (`VICTORY_VIEW_STORE=1`; off by
//! default; with `VICTORY_AB` on and off while the title runs). Notes:
//! `re_notes/viewstore.md`.
//!
//! A title slot made from a new record becomes a `CreateShaderResourceView`
//! or `CreateUnorderedAccessView` (and the same again for its raw twin): 13,000
//! to 16,000 a frame in the tables of the title's own slots
//! (`re_notes/readiness.md`). The title fills new tables every frame, but the
//! views in them are mostly views it had before. A view the driver made is a
//! function of the resource and the description it was given, so a
//! descriptor made earlier from the same two can be copied
//! (`CopyDescriptorsSimple`) instead of made again.
//!
//! The store's key ([`Key`]) is exactly what reaches the driver: the host
//! resource (by the copy that owns it: [`Store`] holds a `Weak` of it, so the
//! address cannot name another one while the entry lives), its width (which
//! the raw twin's window depends on), and every field of the final
//! description: kind (shader resource or unordered access), format,
//! component mapping, first element, elements, structure stride, flags and
//! counter offset, and whether a raw twin was made beside it. Everything
//! before the driver's call (finding the copy, the view's own bytes, the
//! offsets, the host's checks) is done as before on every ask; only the
//! driver's making is replaced by a copy of what it made for the same input.
//!
//! An entry dies when its place is taken by a newer one (each stripe is a
//! ring), and can never be found once its copy is let go: a key names the
//! copy by address, the ask holds the copy it found, and while the entry's
//! `Weak` lives no other copy can have that address. A copy turning
//! card-only or moving its bytes elsewhere is another copy (another address),
//! or another description (another key). The store's descriptors live in a
//! heap of its own that the card never sees; the title's heaps being made
//! again does not concern it.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use windows::Win32::Graphics::Direct3D12::*;

/// Whether stored views are copied instead of made again.
pub(crate) fn on() -> bool {
    crate::opted!("VICTORY_VIEW_STORE")
}

/// Whether the store is set or named in `VICTORY_AB` (then the asks are timed
/// in both phases).
pub(crate) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        crate::switch::on("VICTORY_VIEW_STORE")
            || std::env::var("VICTORY_AB").is_ok_and(|ab| ab.split([',', '+']).any(|s| s.trim() == "VICTORY_VIEW_STORE"))
    })
}

/// The census (`VICTORY_VIEW_STORE_CHECK=1`, diagnostics): with the store on,
/// a view found in it is made by the driver all the same and the two
/// descriptors compared byte for byte; the made one is used.
pub(crate) fn check() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| cfg!(feature = "diagnostics") && crate::switch::on("VICTORY_VIEW_STORE_CHECK"))
}

/// Everything the driver is given for a buffer view (see the module's words).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) struct Key {
    /// Unordered access (else a shader resource view).
    pub unordered: bool,
    /// The address of the host copy (`Arc<Shadow>`) that owns the resource.
    pub owner: usize,
    /// The resource's interface pointer.
    pub resource: usize,
    /// The resource's bytes.
    pub width: u64,
    pub format: i32,
    /// Shader resource views only (0 for unordered access).
    pub mapping: u32,
    pub first: u64,
    pub count: u32,
    pub stride: u32,
    pub flags: i32,
    /// Unordered access only (0 for shader resource views).
    pub counter: u64,
    /// Its raw twin: none (0), made in the thread's staged place, where a
    /// twin off 16 bytes is moved (1), or made elsewhere, where it is not (2).
    pub twin: u8,
}

impl Key {
    /// The key of a buffer shader resource view; `None` for another dimension.
    pub(crate) fn srv(owner: usize, resource: usize, width: u64, desc: &D3D12_SHADER_RESOURCE_VIEW_DESC, twin: u8) -> Option<Key> {
        if desc.ViewDimension != D3D12_SRV_DIMENSION_BUFFER {
            return None;
        }
        // SAFETY: a buffer view's union member.
        let b = unsafe { desc.Anonymous.Buffer };
        Some(Key {
            unordered: false,
            owner,
            resource,
            width,
            format: desc.Format.0,
            mapping: desc.Shader4ComponentMapping,
            first: b.FirstElement,
            count: b.NumElements,
            stride: b.StructureByteStride,
            flags: b.Flags.0,
            counter: 0,
            twin,
        })
    }

    /// The key of a buffer unordered access view without a counter resource;
    /// `None` for another dimension.
    pub(crate) fn uav(owner: usize, resource: usize, width: u64, desc: &D3D12_UNORDERED_ACCESS_VIEW_DESC, twin: u8) -> Option<Key> {
        if desc.ViewDimension != D3D12_UAV_DIMENSION_BUFFER {
            return None;
        }
        // SAFETY: a buffer view's union member.
        let b = unsafe { desc.Anonymous.Buffer };
        Some(Key {
            unordered: true,
            owner,
            resource,
            width,
            format: desc.Format.0,
            mapping: 0,
            first: b.FirstElement,
            count: b.NumElements,
            stride: b.StructureByteStride,
            flags: b.Flags.0,
            counter: b.CounterOffsetInBytes,
            twin,
        })
    }

    fn spread(&self) -> u64 {
        let mut h = Quick::default();
        self.hash(&mut h);
        h.finish()
    }
}

/// A multiply-and-rotate hash of whole words (the keys are a dozen words).
#[derive(Default)]
pub(crate) struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        // (The high bits pick the stripe, the low ones the map's bucket.)
        let x = self.0 ^ (self.0 >> 29);
        x.wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (x >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(u64::from(i));
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }
    fn write_i32(&mut self, i: i32) {
        self.write_u64(i as u32 as u64);
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

/// An entry: its key, the copy it was made on, the frame it was last served or made in.
struct Entry<O> {
    key: Key,
    owner: Weak<O>,
    made: u64,
    used: u64,
}

struct Stripe<O> {
    map: HashMap<Key, u32, BuildHasherDefault<Quick>>,
    places: Vec<Option<Entry<O>>>,
    next: u32,
}

/// How a view was asked of the store.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Found {
    /// Copied from the store: made in this frame, or in an earlier one.
    Served { this_frame: bool },
    /// Not there.
    Missed,
}

/// Descriptors made before, by [`Key`], two places each (the view and its
/// raw twin), in a heap of our own the card does not see.
pub(crate) struct Store<O> {
    device: ID3D12Device,
    _heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    per: u32,
    stripes: Box<[Mutex<Stripe<O>>]>,
    /// Whether places are copied as plain bytes: 0 not yet known, 1 yes, 2
    /// no. Learnt from the first [`PROBES`] entries kept: each is copied by
    /// the device (`CopyDescriptorsSimple`) and its bytes compared with the
    /// made descriptor's; all the same, and the places are plain memory a
    /// descriptor is all of (the step's bytes), as the device copies them.
    raw: std::sync::atomic::AtomicU8,
    probes: std::sync::atomic::AtomicU32,
}

/// Entries kept by the device's copy and compared before copies are plain.
const PROBES: u32 = 256;

// SAFETY: descriptor heaps and the device are free-threaded; the places are
// written and read under their stripe's lock only.
unsafe impl<O: Send + Sync> Send for Store<O> {}
// SAFETY: as above.
unsafe impl<O: Send + Sync> Sync for Store<O> {}

const STRIPES: usize = 64;

impl<O> Store<O> {
    /// A store of `places` views (rounded up to whole stripes).
    pub(crate) fn new(device: &ID3D12Device, places: u32) -> Option<Store<O>> {
        let per = places.div_ceil(STRIPES as u32).max(1);
        // SAFETY: plain heap creation and queries.
        let (heap, start, step) = unsafe {
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2 * per * STRIPES as u32,
                    ..Default::default()
                })
                .inspect_err(|e| tracing::warn!(error = %e, "no heap for the store of views: views are made each time"))
                .ok()?;
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            (heap, start, step)
        };
        let stripes = (0..STRIPES)
            .map(|_| {
                Mutex::new(Stripe {
                    map: HashMap::with_capacity_and_hasher(per as usize, BuildHasherDefault::default()),
                    places: (0..per).map(|_| None).collect(),
                    next: 0,
                })
            })
            .collect();
        let raw = std::sync::atomic::AtomicU8::new(if raw_wanted() && step <= 64 { 0 } else { 2 });
        Some(Store { device: device.clone(), _heap: heap, start, step, per, stripes, raw, probes: std::sync::atomic::AtomicU32::new(0) })
    }

    fn stripe(&self, key: &Key) -> (usize, std::sync::MutexGuard<'_, Stripe<O>>) {
        let s = (key.spread() >> 58) as usize % STRIPES;
        (s, self.stripes[s].lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn place(&self, stripe: usize, local: u32, which: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        let p = stripe * self.per as usize + local as usize;
        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.start + (2 * p + which) * self.step }
    }

    fn copy(&self, to: D3D12_CPU_DESCRIPTOR_HANDLE, from: D3D12_CPU_DESCRIPTOR_HANDLE) {
        if self.raw.load(Relaxed) == 1 {
            // SAFETY: as below; the places are plain memory of `step` bytes
            // a descriptor (learnt, `raw`).
            unsafe { std::ptr::copy_nonoverlapping(from.ptr as *const u8, to.ptr as *mut u8, self.step) };
            return;
        }
        // SAFETY: both are places in heaps the card does not see (the
        // caller's are this thread's own, `staged`), and the store's are
        // under their stripe's lock.
        unsafe { self.device.CopyDescriptorsSimple(1, to, from, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
    }

    /// While copies are not known to be plain: whether the device's copy of
    /// `from` at `to` is its bytes.
    fn probe(&self, to: D3D12_CPU_DESCRIPTOR_HANDLE, from: D3D12_CPU_DESCRIPTOR_HANDLE) {
        if self.raw.load(Relaxed) != 0 {
            return;
        }
        let mut a = [0u8; 64];
        let mut b = [0u8; 64];
        let n = self.step;
        let same = crate::host::read_into(to.ptr as *const u8, &mut a[..n])
            && crate::host::read_into(from.ptr as *const u8, &mut b[..n])
            && a[..n] == b[..n]
            && a[..n].iter().any(|&x| x != 0);
        if !same {
            self.raw.store(2, Relaxed);
            tracing::info!("store of buffer views: the device's copy is not the descriptor's bytes; copied by the device");
        } else if self.probes.fetch_add(1, Relaxed) + 1 == PROBES {
            let _ = self.raw.compare_exchange(0, 1, Relaxed, Relaxed);
            tracing::info!(probes = PROBES, step = self.step, "store of buffer views: descriptors are copied as their bytes from here on");
        }
    }

    /// Whether places are copied as plain bytes now.
    pub(crate) fn raw(&self) -> bool {
        self.raw.load(Relaxed) == 1
    }

    /// If `key` is stored (made on `owner`), copies its view to `at` and its
    /// twin to `twin` (when the key has one).
    pub(crate) fn serve(&self, key: &Key, owner: &Arc<O>, at: D3D12_CPU_DESCRIPTOR_HANDLE, twin: Option<D3D12_CPU_DESCRIPTOR_HANDLE>, frame: u64) -> Found {
        let (s, mut stripe) = self.stripe(key);
        let Some(&local) = stripe.map.get(key) else {
            return Found::Missed;
        };
        let Some(entry) = stripe.places[local as usize].as_mut() else {
            return Found::Missed;
        };
        // (The key names the owner by address, and the entry's `Weak` keeps
        // that address its own: the same owner, alive since the ask holds it.)
        if !std::ptr::eq(entry.owner.as_ptr(), Arc::as_ptr(owner)) || (key.twin != 0) != twin.is_some() {
            return Found::Missed;
        }
        let this_frame = entry.made == frame;
        entry.used = frame;
        self.copy(at, self.place(s, local, 0));
        if let Some(twin) = twin {
            self.copy(twin, self.place(s, local, 1));
        }
        drop(stripe);
        Found::Served { this_frame }
    }

    /// Keeps a copy of the view just made at `at` (and its twin at `twin`)
    /// for `key`; the oldest entry of the stripe gives its place. Returns
    /// whether a live entry (its owner not let go) was put out for it.
    pub(crate) fn keep(&self, key: &Key, owner: &Arc<O>, at: D3D12_CPU_DESCRIPTOR_HANDLE, twin: Option<D3D12_CPU_DESCRIPTOR_HANDLE>, frame: u64) -> Put {
        if (key.twin != 0) != twin.is_some() {
            return Put::No;
        }
        let (s, mut stripe) = self.stripe(key);
        if stripe.map.contains_key(key) {
            return Put::No;
        }
        let local = stripe.next;
        stripe.next = (local + 1) % self.per;
        let mut put = Put::Free;
        if let Some(old) = stripe.places[local as usize].take() {
            stripe.map.remove(&old.key);
            put = if old.owner.strong_count() > 0 { Put::Live } else { Put::Dead };
        }
        self.copy(self.place(s, local, 0), at);
        self.probe(self.place(s, local, 0), at);
        if let Some(twin) = twin {
            self.copy(self.place(s, local, 1), twin);
            self.probe(self.place(s, local, 1), twin);
        }
        stripe.places[local as usize] = Some(Entry { key: *key, owner: Arc::downgrade(owner), made: frame, used: frame });
        stripe.map.insert(*key, local);
        put
    }

    /// The census: whether the stored view of `key` is byte for byte what
    /// was just made at `at` (and its twin at `twin`); `None` if not stored.
    pub(crate) fn same(&self, key: &Key, owner: &Arc<O>, at: D3D12_CPU_DESCRIPTOR_HANDLE, twin: Option<D3D12_CPU_DESCRIPTOR_HANDLE>, frame: u64) -> Option<(bool, bool)> {
        let (s, mut stripe) = self.stripe(key);
        let &local = stripe.map.get(key)?;
        let entry = stripe.places[local as usize].as_mut()?;
        if !std::ptr::eq(entry.owner.as_ptr(), Arc::as_ptr(owner)) || (key.twin != 0) != twin.is_some() {
            return None;
        }
        let this_frame = entry.made == frame;
        entry.used = frame;
        let bytes = |h: D3D12_CPU_DESCRIPTOR_HANDLE| {
            let mut b = [0u8; 64];
            let n = self.step.min(64);
            crate::host::read_into(h.ptr as *const u8, &mut b[..n]).then_some(b)
        };
        let mut same = bytes(at).is_some() && bytes(at) == bytes(self.place(s, local, 0));
        if let Some(twin) = twin {
            same &= bytes(twin).is_some() && bytes(twin) == bytes(self.place(s, local, 1));
        }
        drop(stripe);
        Some((same, this_frame))
    }

    /// Entries held now (tests, the line).
    pub(crate) fn len(&self) -> usize {
        self.stripes.iter().map(|s| s.lock().unwrap_or_else(|e| e.into_inner()).map.len()).sum()
    }
}

/// What [`Store::keep`] did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Put {
    /// Not kept (there already, or the twin's presence differs from the key's).
    No,
    /// In a free place.
    Free,
    /// In the place of an entry whose owner is alive.
    Live,
    /// In the place of an entry whose owner was let go.
    Dead,
}

/// Whether the store may copy descriptors as their bytes once it has seen
/// that the device's copies are just that (`VICTORY_VIEW_STORE_RAW=0`: always
/// by the device).
fn raw_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_VIEW_STORE_RAW").is_none_or(|v| v != "0"))
}

/// The store of the host's buffer views, made at the first ask with the store on.
pub(crate) fn store() -> Option<&'static Store<crate::shadow::Shadow>> {
    static STORE: OnceLock<Option<Store<crate::shadow::Shadow>>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let places = std::env::var("VICTORY_VIEW_STORE_PLACES").ok().and_then(|v| v.parse().ok()).unwrap_or(131_072u32).clamp(64, 1 << 20);
            let store = Store::new(&crate::host::host()?.device, places);
            tracing::info!(places, made = store.is_some(), "store of buffer views (VICTORY_VIEW_STORE)");
            store
        })
        .as_ref()
}

/// Counted since the last line.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Count {
    /// Buffer views asked with the store on.
    Asked,
    /// Served from the store, made in the same frame.
    ServedSameFrame,
    /// Served from the store, made in an earlier frame.
    ServedEarlier,
    /// Not in the store (then made and kept).
    Missed,
    /// Kept in a free place, in that of a live entry, of a dead one.
    KeptFree,
    KeptLive,
    KeptDead,
    /// The census: compared, and of them different.
    Compared,
    Differed,
    /// Cycles of the driver's making (both phases) and of serving, and how many of each.
    MadeCycles,
    Made,
    ServedCycles,
    /// Buffer views made where the store cannot serve (not made beside the heap).
    NotStaged,
    /// `VICTORY_ONE_LOOKUP`: copies taken from the slot's making, copies
    /// looked up (none to take), and the census: compared, differed.
    HomeUsed,
    HomeLookedUp,
    HomeCompared,
    HomeDiffered,
}

const COUNTS: usize = 17;
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

pub(crate) fn count(what: Count, n: u64) {
    COUNTED[what as usize].fetch_add(n, Relaxed);
}

/// Where a buffer view's slot making goes (`VICTORY_VIEW_STORE_PARTS=1`,
/// both phases alike): `HostHeap::mirror`'s steps for a draw's buffer view
/// whose slot is made from a new record, and inside the making, what comes
/// before the driver (the copy found, the view's own bytes, the description).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Part {
    /// The slot's lock taken, the record's view looked up.
    Look,
    /// `note_buffer`: the queue, spans, the table of strides, the sets.
    Note,
    /// `make_twinned` whole (with `Find` and the driver or the store).
    Make,
    /// The slot's descriptor and twin copied in (`put`, `twin_made`).
    Put,
    /// The slot's hold (`keep`).
    Keep,
    /// The quick key, the lock let go, stale slots unmade.
    After,
    /// Inside any buffer view's making: everything before the driver's call
    /// or the store.
    Find,
}

const PARTS: usize = 7;
const PART_NAMES: [&str; PARTS] = ["look", "note", "make", "put", "keep", "after", "(any making) before the driver"];
static PART_SUMS: [[AtomicU64; 2]; PARTS] = [const { [const { AtomicU64::new(0) }; 2] }; PARTS];

/// Whether the parts are timed.
pub(crate) fn parts() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_VIEW_STORE_PARTS"))
}

/// A clock read at the seams of one slot's making.
pub(crate) struct Clock(Option<u64>);

impl Clock {
    pub(crate) fn start(on: bool) -> Clock {
        Clock((on && parts()).then(cycles))
    }
    #[inline]
    pub(crate) fn lap(&mut self, part: Part) {
        if let Some(last) = self.0 {
            let now = cycles();
            PART_SUMS[part as usize][0].fetch_add(now.wrapping_sub(last), Relaxed);
            PART_SUMS[part as usize][1].fetch_add(1, Relaxed);
            self.0 = Some(now);
        }
    }
}

/// The processor's counter (as `crate::tablecosts` reads it).
pub(crate) fn cycles() -> u64 {
    // SAFETY: every x86-64 processor has both.
    unsafe {
        core::arch::x86_64::_mm_lfence();
        core::arch::x86_64::_rdtsc()
    }
}

fn per_ns() -> f64 {
    static RATE: OnceLock<f64> = OnceLock::new();
    *RATE.get_or_init(|| {
        let (began, first) = (std::time::Instant::now(), cycles());
        while began.elapsed() < std::time::Duration::from_millis(20) {
            std::hint::spin_loop();
        }
        (cycles() - first) as f64 / began.elapsed().as_nanos() as f64
    })
}

/// With the frame line.
pub(crate) fn line(frames: f64) {
    if !wanted() && !crate::descriptor::host::one_lookup_named() {
        if parts() {
            parts_line(frames, per_ns());
        }
        return;
    }
    let c: [u64; COUNTS] = COUNTED.each_ref().map(|c| c.swap(0, Relaxed));
    let f = |n: u64| n as f64 / frames;
    let rate = per_ns();
    let made_ns = c[Count::MadeCycles as usize] as f64 / rate;
    let served = c[Count::ServedSameFrame as usize] + c[Count::ServedEarlier as usize];
    let served_ns = c[Count::ServedCycles as usize] as f64 / rate;
    parts_line(frames, rate);
    tracing::info!(
        "store of buffer views per frame (VICTORY_VIEW_STORE now {}): {:.0} asked, {:.0} served ({:.0} made in the same frame, {:.0} \
         earlier), {:.0} missed; kept {:.0} in free places, {:.0} over live entries, {:.0} over dead ones; {} held; made by the driver \
         {:.0} ({:.2} ms, {:.0} ns each), served {:.2} ms ({:.0} ns each); not beside the heap {:.0}; census (VICTORY_VIEW_STORE_CHECK) \
         {:.0} compared, {} differed; readying's copy (VICTORY_ONE_LOOKUP now {}): {:.0} taken from the making, {:.0} looked up, \
         census (VICTORY_ONE_LOOKUP_CHECK) {:.0} compared, {} differed",
        if on() { "on" } else { "off" },
        f(c[Count::Asked as usize]),
        f(served),
        f(c[Count::ServedSameFrame as usize]),
        f(c[Count::ServedEarlier as usize]),
        f(c[Count::Missed as usize]),
        f(c[Count::KeptFree as usize]),
        f(c[Count::KeptLive as usize]),
        f(c[Count::KeptDead as usize]),
        STORE_HELD.load(Relaxed),
        f(c[Count::Made as usize]),
        made_ns / 1e6 / frames,
        made_ns / c[Count::Made as usize].max(1) as f64,
        served_ns / 1e6 / frames,
        served_ns / served.max(1) as f64,
        f(c[Count::NotStaged as usize]),
        f(c[Count::Compared as usize]),
        c[Count::Differed as usize],
        if crate::descriptor::host::one_lookup() { "on" } else { "off" },
        f(c[Count::HomeUsed as usize]),
        f(c[Count::HomeLookedUp as usize]),
        f(c[Count::HomeCompared as usize]),
        c[Count::HomeDiffered as usize],
    );
}

fn parts_line(frames: f64, rate: f64) {
    if !parts() {
        return;
    }
    let mut out = String::new();
    for (name, sums) in PART_NAMES.iter().zip(&PART_SUMS) {
        let (c, n) = (sums[0].swap(0, Relaxed) as f64 / rate, sums[1].swap(0, Relaxed));
        if n > 0 {
            use std::fmt::Write;
            let _ = write!(out, "{name} {:.2} ms ({:.0} times, {:.0} ns each); ", c / 1e6 / frames, n as f64 / frames, c / n as f64);
        }
    }
    tracing::info!(
        "buffer view slots made by draws, by part, per frame (VICTORY_VIEW_STORE_PARTS=1, store now {}): {out}",
        if on() { "on" } else { "off" }
    );
}

/// Entries the store holds (free places taken; a place once taken stays taken).
static STORE_HELD: AtomicU64 = AtomicU64::new(0);

/// Notes what [`Store::keep`] did.
pub(crate) fn kept(put: Put) {
    match put {
        Put::No => {}
        Put::Free => {
            count(Count::KeptFree, 1);
            STORE_HELD.fetch_add(1, Relaxed);
        }
        Put::Live => count(Count::KeptLive, 1),
        Put::Dead => count(Count::KeptDead, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srv(first: u64, count: u32, stride: u32, format: i32, raw: u8) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
        D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(format),
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    FirstElement: first,
                    NumElements: count,
                    StructureByteStride: stride,
                    Flags: if raw != 0 { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE },
                },
            },
        }
    }

    /// Every field the driver is given tells two keys apart; the same input is the same key.
    #[test]
    fn every_field_the_driver_is_given_is_in_the_key() {
        let base = Key::srv(1, 2, 4096, &srv(4, 10, 0, 42, 0), 1).unwrap();
        assert_eq!(Some(base), Key::srv(1, 2, 4096, &srv(4, 10, 0, 42, 0), 1));
        assert_eq!(base.spread(), Key::srv(1, 2, 4096, &srv(4, 10, 0, 42, 0), 1).unwrap().spread());
        let others = [
            Key::srv(3, 2, 4096, &srv(4, 10, 0, 42, 0), 1),
            Key::srv(1, 3, 4096, &srv(4, 10, 0, 42, 0), 1),
            Key::srv(1, 2, 8192, &srv(4, 10, 0, 42, 0), 1),
            Key::srv(1, 2, 4096, &srv(5, 10, 0, 42, 0), 1),
            Key::srv(1, 2, 4096, &srv(4, 11, 0, 42, 0), 1),
            Key::srv(1, 2, 4096, &srv(4, 10, 16, 0, 0), 1),
            Key::srv(1, 2, 4096, &srv(4, 10, 0, 41, 0), 1),
            Key::srv(1, 2, 4096, &srv(4, 10, 0, 1, 1), 1),
            Key::srv(1, 2, 4096, &srv(4, 10, 0, 42, 0), 0),
            Key::srv(1, 2, 4096, &{
                let mut d = srv(4, 10, 0, 42, 0);
                d.Shader4ComponentMapping = 0;
                d
            }, 1),
            Key::srv(1, 2, 4096, &srv(4, 10, 0, 42, 0), 2),
        ];
        for other in others {
            assert_ne!(Some(base), other);
        }
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(42),
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV { FirstElement: 4, NumElements: 10, StructureByteStride: 0, CounterOffsetInBytes: 0, Flags: D3D12_BUFFER_UAV_FLAG_NONE },
            },
        };
        let u = Key::uav(1, 2, 4096, &uav, 1).unwrap();
        assert_ne!(u, Key { mapping: 0, unordered: false, ..u });
        assert_ne!(Some(u), Key::uav(1, 2, 4096, &{
            let mut d = uav;
            d.Anonymous.Buffer.CounterOffsetInBytes = 4096;
            d
        }, 1));
        // Not a buffer's view: no key.
        let mut texture = srv(0, 0, 0, 28, 0);
        texture.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
        assert!(Key::srv(1, 2, 4096, &texture, 0).is_none());
    }

    /// On the host device: a view served from the store is byte for byte the
    /// one the driver makes; an entry is found only for its own owner and
    /// twin; a full stripe gives its oldest place; an owner let go leaves a
    /// dead entry.
    #[test]
    fn a_copied_view_is_the_made_one() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        let device = &host.device;
        // Two places a stripe.
        let Some(store) = Store::<ID3D12Resource>::new(device, 2 * STRIPES as u32) else {
            return;
        };
        // SAFETY: plain heap creation and queries.
        let (heap, start, step) = unsafe {
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 8,
                    ..Default::default()
                })
                .unwrap();
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            (heap, start, device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize)
        };
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + i * step };
        let bytes = |h: D3D12_CPU_DESCRIPTOR_HANDLE| {
            let mut b = vec![0u8; step];
            assert!(crate::host::read_into(h.ptr as *const u8, &mut b));
            b
        };
        let (a, _) = host.shared_buffer(1 << 16).unwrap();
        let (b, _) = host.shared_buffer(1 << 16).unwrap();
        let (a, b) = (Arc::new(a), Arc::new(b));
        use windows::core::Interface;
        let make = |owner: &Arc<ID3D12Resource>, desc: &D3D12_SHADER_RESOURCE_VIEW_DESC, to: D3D12_CPU_DESCRIPTOR_HANDLE| {
            // SAFETY: a live buffer and a place of our heap.
            unsafe { device.CreateShaderResourceView(&**owner, Some(desc), to) };
        };
        let key_of = |owner: &Arc<ID3D12Resource>, desc: &D3D12_SHADER_RESOURCE_VIEW_DESC, twin: u8| {
            Key::srv(Arc::as_ptr(owner) as usize, owner.as_raw() as usize, 1 << 16, desc, twin).unwrap()
        };
        let (view, twin) = (srv(16, 64, 0, 42, 0), srv(16, 64, 0, 39, 1));
        let key = key_of(&a, &view, 1);
        // Made, kept, served into other places: the same bytes.
        make(&a, &view, at(0));
        make(&a, &twin, at(1));
        assert_eq!(store.serve(&key, &a, at(2), Some(at(3)), 7), Found::Missed);
        assert_eq!(store.keep(&key, &a, at(0), Some(at(1)), 7), Put::Free);
        assert_eq!(store.keep(&key, &a, at(0), Some(at(1)), 7), Put::No);
        assert_eq!(store.same(&key, &a, at(0), Some(at(1)), 7), Some((true, true)));
        assert_eq!(store.serve(&key, &a, at(2), Some(at(3)), 7), Found::Served { this_frame: true });
        assert_eq!((bytes(at(2)), bytes(at(3))), (bytes(at(0)), bytes(at(1))));
        assert_eq!(store.serve(&key, &a, at(4), Some(at(5)), 8), Found::Served { this_frame: false });
        assert_eq!(bytes(at(4)), bytes(at(0)));
        // Another buffer's view of the same window is another key and other bytes.
        let other = key_of(&b, &view, 1);
        assert_ne!(other, key);
        assert_eq!(store.serve(&other, &b, at(2), Some(at(3)), 8), Found::Missed);
        make(&b, &view, at(6));
        assert_ne!(bytes(at(6)), bytes(at(0)), "the address is in the descriptor");
        // The census sees a descriptor that is not the stored one.
        assert_eq!(store.same(&key, &a, at(6), Some(at(1)), 8), Some((false, false)));
        // An owner by another address is not served the entry, even with the key.
        assert_eq!(store.serve(&key, &b, at(2), Some(at(3)), 8), Found::Missed);
        // Without its twin, the key differs; a twin asked of an entry without one is refused.
        assert_eq!(store.keep(&key, &a, at(0), None, 8), Put::No);
        // A stripe of two places: the third key in it puts out the oldest.
        let s = (key.spread() >> 58) as usize % STRIPES;
        let mut same_stripe = Vec::new();
        let mut first = 17;
        while same_stripe.len() < 2 {
            let k = key_of(&a, &srv(first, 64, 0, 42, 0), 1);
            if (k.spread() >> 58) as usize % STRIPES == s {
                same_stripe.push(k);
            }
            first += 1;
        }
        assert_eq!(store.keep(&same_stripe[0], &a, at(0), Some(at(1)), 9), Put::Free);
        assert_eq!(store.keep(&same_stripe[1], &a, at(0), Some(at(1)), 9), Put::Live);
        assert_eq!(store.serve(&key, &a, at(2), Some(at(3)), 9), Found::Missed, "the oldest entry gave its place");
        // An owner let go: its entry is dead when its place is taken.
        // (Another owner of the same resource: another `Arc`.)
        let c = Arc::new((*a).clone());
        let mut ck = None;
        let mut first = 0;
        while ck.is_none() {
            let k = key_of(&c, &srv(first, 64, 0, 42, 0), 0);
            if (k.spread() >> 58) as usize % STRIPES == s {
                ck = Some(k);
            }
            first += 1;
        }
        make(&c, &view, at(7));
        assert_eq!(store.keep(&ck.unwrap(), &c, at(7), None, 9), Put::Live);
        drop(c);
        assert_eq!(store.keep(&key, &a, at(0), Some(at(1)), 10), Put::Live);
        assert_eq!(store.keep(&same_stripe[0], &a, at(0), Some(at(1)), 10), Put::Dead);
        assert!(store.len() >= 2);
        // Once the device's copies were seen to be the bytes, copies are plain
        // and give the same bytes.
        let mut first = 1000;
        while !store.raw() && first < 200_000 {
            let k = key_of(&a, &srv(first, 64, 0, 42, 0), 1);
            make(&a, &srv(first, 64, 0, 42, 0), at(0));
            make(&a, &twin, at(1));
            store.keep(&k, &a, at(0), Some(at(1)), 11);
            first += 1;
        }
        assert!(store.raw() || !raw_wanted());
        let k = key_of(&a, &srv(first - 1, 64, 0, 42, 0), 1);
        assert_eq!(store.serve(&k, &a, at(2), Some(at(3)), 11), Found::Served { this_frame: true });
        assert_eq!((bytes(at(2)), bytes(at(3))), (bytes(at(0)), bytes(at(1))));
        drop(heap);
        // SAFETY: a plain query.
        assert!(unsafe { device.GetDeviceRemovedReason() }.is_ok());
    }
}
