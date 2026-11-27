//! Host state a draw would set again unchanged (`VICTORY_SAME_STATE=1`; off
//! by default; with `VICTORY_AB` on and off while the title runs).
//!
//! A draw's `bind` and `prepare` give the host list its user data (root
//! constants), its root views and its vertex and index buffers every time,
//! and the title's own calls give it the topology, viewports and scissors
//! every time it makes them. What a PC renderer does is filter what the
//! list already has. Here, per [`crate::draw::State`], what was last given
//! to which host list:
//!
//! - **Root arguments** (constants, and root views by address) are kept by
//!   root parameter for the graphics root signature they were given under:
//!   setting a root signature leaves every root argument undefined, so they
//!   are forgotten whenever `bind` sets one (also when the heaps change,
//!   which sets the root signature again). Compute is left alone: our own
//!   passes record compute work into the same lists between dispatches.
//! - **A title root view** is skipped with the work that finds its host copy
//!   and asks for its refresh, by its title address, while the list's writes
//!   of title memory ([`crate::host::HostList::writes`]) and the card-only
//!   count ([`crate::cardonly::promotions`]) are what they were: the rule of
//!   `crate::listcost` for a buffer view, and the same thing it leans on (the
//!   host copy an address finds does not change within a list between the
//!   title's writes). A constant buffer copied into scratch memory (not
//!   256-byte aligned on the host) is copied every time, as before.
//! - **Vertex and index buffers** likewise, by the title's views of the
//!   slots the input layout reads (and which slots), under the same rule.
//!   The rectangles path sets vertex buffers of its own and forgets them.
//! - **Topology, viewports, scissors, blend factor, stencil reference and
//!   depth bounds** by value, per host list.
//!
//! Everything is forgotten when the state is given another host list, when
//! a list continues after a cut (`State::replay`), and while the switch is
//! off (so that turning it on mid-list starts from nothing).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether draws leave out what the host list has already.
pub(crate) fn on() -> bool {
    crate::opted!("VICTORY_SAME_STATE")
}

/// A root argument as the host list was given it.
#[derive(Clone, Debug, PartialEq)]
enum Arg {
    /// 32-bit constants from offset 0.
    Words(Vec<u32>),
    /// A root view of ours, by kind (0 constant buffer, 1 shader resource,
    /// 2 unordered access) and host address.
    Address(u8, u64),
    /// A title root view: its title address and kind, the list's writes and
    /// card-only count when it was given, and the host address it got.
    Title { address: u64, srv: bool, writes: u64, cards: u64, gpu: u64 },
}

/// What vertex buffers the list was given from: the slots the input layout
/// reads, the title's view of each of them, the list's writes and card-only
/// count.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VertexKey {
    pub(crate) slots: u32,
    pub(crate) views: [(u64, u32, u32); 32],
    pub(crate) writes: u64,
    pub(crate) cards: u64,
}

/// What the index buffer was given from: the title's view (address, size,
/// format), the list's writes and card-only count.
pub(crate) type IndexKey = ((u64, u32, u32), u64, u64);

/// Fixed-function state given to the list, by value.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fixed {
    topology: Option<i32>,
    viewports: Option<Vec<[u32; 6]>>,
    scissors: Option<Vec<[i32; 4]>>,
    blend: Option<Option<[u32; 4]>>,
    stencil: Option<u32>,
    bounds: Option<[u32; 2]>,
}

/// What a title list's state last gave its host list (see the module).
#[derive(Default)]
pub(crate) struct Given {
    /// The host list (0: none yet).
    list: usize,
    /// The graphics root signature the root arguments were given under.
    root: usize,
    args: Vec<Option<Arg>>,
    vertex: Option<VertexKey>,
    index: Option<IndexKey>,
    fixed: Fixed,
}

impl Given {
    /// Forgets everything.
    pub(crate) fn forget(&mut self) {
        let list = self.list;
        *self = Given::default();
        self.list = list;
    }

    /// Whether to filter for host list `list` now: false while the switch is
    /// off (and nothing is kept then); everything is forgotten when the list
    /// is another one.
    pub(crate) fn active(&mut self, list: usize) -> bool {
        self.active_as(list, on())
    }

    fn active_as(&mut self, list: usize, on: bool) -> bool {
        if !on {
            if self.list != 0 {
                *self = Given::default();
            }
            return false;
        }
        if self.list != list {
            *self = Given::default();
            self.list = list;
        }
        true
    }

    /// The graphics root signature `root` was set on the list: every root
    /// argument is undefined from here on.
    pub(crate) fn root_set(&mut self, root: usize) {
        self.args.clear();
        self.root = root;
    }

    fn arg(&self, param: u32) -> Option<&Arg> {
        self.args.get(param as usize)?.as_ref()
    }

    fn put(&mut self, param: u32, arg: Arg) {
        let p = param as usize;
        if self.args.len() <= p {
            self.args.resize(p + 1, None);
        }
        self.args[p] = Some(arg);
    }

    /// Whether root parameter `param` has these constants already; if not,
    /// they are noted as given.
    pub(crate) fn same_words(&mut self, param: u32, words: &[u32]) -> bool {
        if matches!(self.arg(param), Some(Arg::Words(w)) if w.as_slice() == words) {
            return true;
        }
        self.put(param, Arg::Words(words.to_vec()));
        false
    }

    /// Whether root parameter `param` has this root view of ours already; if
    /// not, it is noted as given.
    pub(crate) fn same_address(&mut self, param: u32, kind: u8, gpu: u64) -> bool {
        if self.arg(param) == Some(&Arg::Address(kind, gpu)) {
            return true;
        }
        self.put(param, Arg::Address(kind, gpu));
        false
    }

    /// The host address root parameter `param` got for the title root view
    /// at `address`, if nothing it depends on changed since.
    pub(crate) fn title_view(&self, param: u32, address: u64, srv: bool, writes: u64, cards: u64) -> Option<u64> {
        match self.arg(param) {
            Some(&Arg::Title { address: a, srv: s, writes: w, cards: c, gpu }) if (a, s, w, c) == (address, srv, writes, cards) => {
                Some(gpu)
            }
            _ => None,
        }
    }

    /// The title root view at `address` was given to parameter `param` as
    /// `gpu`; `keep`: whether a later draw may leave it out (false: what it
    /// got was a copy made now).
    pub(crate) fn title_view_given(&mut self, param: u32, keep: bool, address: u64, srv: bool, writes: u64, cards: u64, gpu: u64) {
        if keep {
            self.put(param, Arg::Title { address, srv, writes, cards, gpu });
        } else if let Some(arg) = self.args.get_mut(param as usize) {
            *arg = None;
        }
    }

    /// Whether the list's vertex buffers were given from `key`.
    pub(crate) fn vertex_is(&self, key: &VertexKey) -> bool {
        self.vertex.as_ref() == Some(key)
    }

    /// The list's vertex buffers were given from `key` (the list as it is
    /// after their refreshes were asked for).
    pub(crate) fn vertex_given(&mut self, key: VertexKey) {
        self.vertex = Some(key);
    }

    /// Vertex buffers were set otherwise.
    pub(crate) fn vertex_set(&mut self) {
        self.vertex = None;
    }

    /// Whether the list's index buffer was given from `key`.
    pub(crate) fn index_is(&self, key: IndexKey) -> bool {
        self.index == Some(key)
    }

    pub(crate) fn index_given(&mut self, key: IndexKey) {
        self.index = Some(key);
    }

    pub(crate) fn same_topology(&mut self, topology: i32) -> bool {
        same(&mut self.fixed.topology, topology)
    }

    pub(crate) fn same_viewports(&mut self, viewports: &[windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT]) -> bool {
        let now = viewports
            .iter()
            .map(|v| [v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth].map(f32::to_bits))
            .collect();
        same(&mut self.fixed.viewports, now)
    }

    pub(crate) fn same_scissors(&mut self, rects: &[windows::Win32::Foundation::RECT]) -> bool {
        let now = rects.iter().map(|r| [r.left, r.top, r.right, r.bottom]).collect();
        same(&mut self.fixed.scissors, now)
    }

    pub(crate) fn same_blend(&mut self, factor: Option<&[f32; 4]>) -> bool {
        same(&mut self.fixed.blend, factor.map(|f| f.map(f32::to_bits)))
    }

    pub(crate) fn same_stencil(&mut self, reference: u32) -> bool {
        same(&mut self.fixed.stencil, reference)
    }

    pub(crate) fn same_bounds(&mut self, min: f32, max: f32) -> bool {
        same(&mut self.fixed.bounds, [min.to_bits(), max.to_bits()])
    }
}

/// Whether `kept` is `now` already; if not, it is from here on.
fn same<T: PartialEq>(kept: &mut Option<T>, now: T) -> bool {
    if kept.as_ref() == Some(&now) {
        return true;
    }
    *kept = Some(now);
    false
}

/// What is counted: root constants, title root views, root views of ours,
/// vertex buffers, index buffer, topology, viewports, scissors, the rest
/// (blend factor, stencil reference, depth bounds).
#[derive(Clone, Copy)]
pub(crate) enum What {
    Constants,
    TitleViews,
    OwnViews,
    Vertex,
    Index,
    Topology,
    Viewports,
    Scissors,
    Other,
}

const KINDS: usize = 9;
const NAMES: [&str; KINDS] = ["root constants", "title root views", "root views of ours", "vertex buffers", "index buffers", "topologies", "viewports", "scissors", "blend, stencil, bounds"];

/// Asked and skipped since the last line, by [`What`]; counted per thread
/// and added every 4,096.
static COUNTED: [AtomicU64; KINDS * 2] = [const { AtomicU64::new(0) }; KINDS * 2];

thread_local! {
    static COUNTING: std::cell::Cell<([u64; KINDS * 2], u32)> = const { std::cell::Cell::new(([0; KINDS * 2], 0)) };
}

/// One `what` was to be given to a list; `skipped`: it had it already.
pub(crate) fn count(what: What, skipped: bool) {
    COUNTING.with(|c| {
        let (mut n, mut asked) = c.get();
        let w = what as usize;
        n[w * 2] += 1;
        n[w * 2 + 1] += u64::from(skipped);
        asked += 1;
        if asked >= 4096 {
            for (total, n) in COUNTED.iter().zip(n) {
                total.fetch_add(n, Relaxed);
            }
            (n, asked) = ([0; KINDS * 2], 0);
        }
        c.set((n, asked));
    });
}

/// With the frame line: per frame over `frames`.
pub(crate) fn line(frames: f64) {
    let n = COUNTED.each_ref().map(|t| t.swap(0, Relaxed) as f64 / frames);
    if n.iter().all(|&n| n == 0.0) {
        return;
    }
    let parts: Vec<String> = NAMES.iter().enumerate().map(|(w, name)| format!("{name} {:.0} ({:.0} skipped)", n[w * 2], n[w * 2 + 1])).collect();
    tracing::info!(
        "host state given to lists per frame (VICTORY_SAME_STATE now {}): {}",
        if on() { "on" } else { "off" },
        parts.join(", ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_arguments_last_until_a_root_signature_is_set() {
        let mut g = Given::default();
        assert!(g.active_as(1, true));
        g.root_set(10);
        assert!(!g.same_words(0, &[1, 2, 3]));
        assert!(g.same_words(0, &[1, 2, 3]));
        assert!(!g.same_words(0, &[1, 2, 4]));
        assert!(!g.same_address(2, 1, 0x1000));
        assert!(g.same_address(2, 1, 0x1000));
        // Another kind at the same address is another argument.
        assert!(!g.same_address(2, 0, 0x1000));
        // A root signature set again: nothing is known.
        g.root_set(10);
        assert!(!g.same_words(0, &[1, 2, 4]));
        assert!(!g.same_address(2, 0, 0x1000));
    }

    #[test]
    fn a_title_root_view_lasts_until_the_list_writes_title_memory() {
        let mut g = Given::default();
        g.active_as(1, true);
        assert_eq!(g.title_view(3, 0x50, true, 7, 0), None);
        g.title_view_given(3, true, 0x50, true, 7, 0, 0x9000);
        assert_eq!(g.title_view(3, 0x50, true, 7, 0), Some(0x9000));
        assert_eq!(g.title_view(3, 0x50, true, 8, 0), None, "the list wrote title memory");
        assert_eq!(g.title_view(3, 0x50, true, 7, 1), None, "a copy went card-only");
        assert_eq!(g.title_view(3, 0x50, false, 7, 0), None, "another kind");
        assert_eq!(g.title_view(3, 0x60, true, 7, 0), None, "another address");
        // A copy made now is not kept, and what was there is forgotten.
        g.title_view_given(3, false, 0x50, true, 7, 0, 0x9000);
        assert_eq!(g.title_view(3, 0x50, true, 7, 0), None);
        // Words in the parameter: not a title view.
        g.same_words(3, &[1]);
        assert_eq!(g.title_view(3, 0x50, true, 7, 0), None);
    }

    #[test]
    fn another_list_or_the_switch_off_forgets_everything() {
        let mut g = Given::default();
        g.active_as(1, true);
        g.root_set(10);
        g.same_words(0, &[5]);
        g.same_topology(4);
        let mut views = [(0, 0, 0); 32];
        views[0] = (0x10, 64, 16);
        let key = VertexKey { slots: 1, views, writes: 3, cards: 0 };
        assert!(!g.vertex_is(&key));
        g.vertex_given(key.clone());
        assert!(g.vertex_is(&key));
        assert!(!g.vertex_is(&VertexKey { writes: 4, ..key.clone() }));
        assert!(!g.vertex_is(&VertexKey { cards: 1, ..key.clone() }));
        assert!(!g.vertex_is(&VertexKey { slots: 3, ..key.clone() }));
        let index = ((0x20, 6, 42), 3, 0);
        assert!(!g.index_is(index));
        g.index_given(index);
        assert!(g.index_is(index));
        assert!(!g.index_is(((0x20, 6, 42), 4, 0)));
        assert!(g.active_as(1, true));
        assert!(g.same_topology(4));
        // A root signature set: vertex and index buffers stay.
        g.root_set(11);
        assert!(g.vertex_is(&key) && g.index_is(index));
        // Another host list.
        assert!(g.active_as(2, true));
        assert!(!g.same_topology(4));
        assert!(!g.same_words(0, &[5]));
        assert!(!g.index_is(index));
        // Off: nothing is kept, and on again starts from nothing.
        g.vertex_given(key.clone());
        assert!(!g.active_as(2, false));
        assert!(g.active_as(2, true));
        assert!(!g.same_topology(4));
        assert!(!g.vertex_is(&key));
        // Vertex buffers set otherwise.
        g.vertex_given(key.clone());
        g.vertex_set();
        assert!(!g.vertex_is(&key));
        // Forgotten after a cut, for the same list.
        g.same_stencil(3);
        g.forget();
        assert!(g.active_as(2, true));
        assert!(!g.same_stencil(3));
    }

    #[test]
    fn fixed_state_is_compared_by_value() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT;
        let mut g = Given::default();
        g.active_as(1, true);
        let v = D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: 1920.0, Height: 1080.0, MinDepth: 0.0, MaxDepth: 1.0 };
        assert!(!g.same_viewports(&[v]));
        assert!(g.same_viewports(&[v]));
        assert!(!g.same_viewports(&[v, v]));
        assert!(!g.same_viewports(&[D3D12_VIEWPORT { Width: 960.0, ..v }]));
        let r = RECT { left: 0, top: 0, right: 8, bottom: 8 };
        assert!(!g.same_scissors(&[r]));
        assert!(g.same_scissors(&[r]));
        assert!(!g.same_blend(None));
        assert!(g.same_blend(None));
        assert!(!g.same_blend(Some(&[1.0; 4])));
        assert!(!g.same_bounds(0.0, 1.0));
        assert!(g.same_bounds(0.0, 1.0));
        // -0.0 and 0.0 are other bits: set again, as the title asked.
        assert!(!g.same_bounds(-0.0, 1.0));
    }
}
