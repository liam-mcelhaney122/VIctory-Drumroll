//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees. Planned:
//! `present` (swap chain).

#[cfg(windows)]
mod ambient;
#[cfg(windows)]
pub mod background;
#[cfg(windows)]
pub mod priority;
#[cfg(windows)]
mod lightprobe;
#[cfg(windows)]
mod texlate;
#[cfg(windows)]
mod texstore;
#[cfg(windows)]
mod texwait;
#[cfg(all(windows, feature = "diagnostics"))]
mod capture;
#[cfg(windows)]
mod compose;
pub mod console;
#[cfg(all(windows, feature = "diagnostics"))]
mod copychanges;
#[cfg(all(windows, feature = "diagnostics"))]
mod copystat;
#[cfg(all(windows, feature = "diagnostics"))]
mod faultbook;
#[cfg(all(windows, feature = "diagnostics"))]
mod chainsample;
#[cfg(all(windows, feature = "diagnostics"))]
mod bufsites;
#[cfg(all(windows, feature = "diagnostics"))]
mod texsites;
#[cfg(windows)]
pub mod callers;
#[cfg(windows)]
mod cardonly;
#[cfg(windows)]
mod narrow;
#[cfg(all(windows, feature = "diagnostics"))]
mod readsites;
#[cfg(all(windows, feature = "diagnostics"))]
mod bufmap;
#[cfg(windows)]
mod cores;
pub mod descriptor;
pub mod device;
#[cfg(windows)]
mod draw;
pub mod dxgi;
pub mod fence;
pub mod frame;
#[cfg(all(windows, feature = "diagnostics"))]
mod book;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod indirect;
#[cfg(windows)]
mod inplace;
#[cfg(windows)]
mod port;
#[cfg(windows)]
pub mod port_buffers;
#[cfg(windows)]
pub mod port_classes;
#[cfg(windows)]
pub mod ownres;
/// Textures brought up to date by announced writes only (`VICTORY_OWN_TEXTURES`).
#[cfg(windows)]
mod owntex;
#[cfg(windows)]
pub mod cardua;
/// The write-combined heap's buffers with unordered access in the own heap's pool (`VICTORY_CARD_UA_HEAP`).
#[cfg(windows)]
pub(crate) mod uaheap;
/// The title's memory regions by its own declaration (`XMemVirtualAlloc`), for the account.
pub mod declared;
#[cfg(windows)]
pub mod piecesplit;
#[cfg(windows)]
pub mod gfxalloc;
#[cfg(windows)]
mod port_cbv;
#[cfg(windows)]
mod rootcb;
#[cfg(windows)]
mod rootlayout;
#[cfg(windows)]
mod constplace;
#[cfg(windows)]
mod consttable;
/// `VICTORY_CONSTANTS_TABLE=1` (`consttable`), for the launcher: the title's buffer creation is
/// to tell the layer at its beginning (`port_classes::making_hook`).
#[cfg(windows)]
pub fn constants_table_wanted() -> bool {
    consttable::wanted()
}
#[cfg(windows)]
pub mod port_descriptors;
#[cfg(windows)]
pub mod tablefill;
#[cfg(windows)]
pub mod tablesfill;
#[cfg(windows)]
mod tablesrest;
#[cfg(windows)]
mod notfilled;
#[cfg(windows)]
mod tablemoves;
#[cfg(windows)]
mod bindholders;
#[cfg(windows)]
mod tablereads;
#[cfg(windows)] pub mod drawcensus;
#[cfg(windows)]
pub mod port_alloc;
#[cfg(windows)]
pub mod ownbuf;
/// The buffers of the title's write-combined general heap in the pool in card
/// memory, and the layer's own steps for them in the queue's order
/// (`VICTORY_OWN_HEAP`).
#[cfg(windows)]
pub mod ownheap;
#[cfg(windows)]
mod pool_cpu;
mod refreshcut;
#[cfg(windows)]
pub mod port_locks;
pub mod port_writes;
#[cfg(windows)]
mod port_journal;
#[cfg(windows)]
mod land;
#[cfg(windows)]
mod landread;
pub mod list;
pub mod object;
pub mod pipeline;
#[cfg(windows)]
mod picked;
#[cfg(windows)]
mod pool;
#[cfg(all(windows, feature = "diagnostics"))]
mod popwatch;
#[cfg(windows)]
mod primitive;
pub mod query;
pub mod queue;
#[cfg(all(windows, feature = "diagnostics"))]
pub mod replay;
#[cfg(windows)]
mod residency;
pub mod resource;
pub mod root;
#[cfg(windows)]
mod safecopy;
#[cfg(windows)]
mod seal;
#[cfg(windows)]
mod sampler;
#[cfg(windows)]
pub mod shader_cache;
pub mod maps;
#[cfg(windows)]
pub mod tiletable;
#[cfg(windows)]
mod memory;
mod memprofile;
#[cfg(windows)]
mod shadow;
#[cfg(windows)]
mod stamps;
#[cfg(windows)]
mod listcost;
#[cfg(windows)]
mod samestate;
#[cfg(windows)]
mod moved;
#[cfg(windows)]
mod tablecensus;
#[cfg(windows)]
mod tablecosts;
#[cfg(windows)]
mod indirectcall;
#[cfg(windows)]
mod bindsplit;
#[cfg(windows)]
mod viewstore;
#[cfg(windows)]
mod viewplace;
#[cfg(windows)]
mod tiles;
pub mod signature;
mod switch;
#[cfg(all(windows, feature = "diagnostics"))]
mod ab;
#[cfg(all(windows, feature = "diagnostics"))]
mod burn;
#[cfg(windows)]
mod tdr;
pub mod fencewait;
#[cfg(windows)]
mod texture;
pub mod timeline;
#[cfg(windows)]
pub mod titlewrite;
#[cfg(windows)]
mod upload;
#[cfg(windows)]
mod portline;
/// Two askers of the write watch: the coherent region's census and the ray-tracing structure
/// memory out of the watch (`VICTORY_POOL0_CENSUS`, `VICTORY_STRUCTURE_MEMORY`).
#[cfg(windows)]
mod pool0;
/// Who asks the write watch and who guards, by region (`re_notes/heapbufs.md`).
mod askcensus;
/// The proof switch of condition (B) (`VICTORY_PROOF`).
mod proof;
#[cfg(windows)]
mod watch;
#[cfg(all(windows, feature = "diagnostics"))]
mod writers;
#[cfg(windows)]
mod texback;

#[cfg(windows)]
pub use host::on_failure;

/// The title's window was asked to close (`WM_CLOSE`): the port-conditions
/// line is printed now, once, as the film's end figure.
#[cfg(windows)]
pub fn window_close_requested() {
    portline::close_requested();
}

/// Whether `switch` is on now, if it is one of those `VICTORY_AB` turns on and
/// off while the title runs (`ab`).
#[cfg(all(windows, feature = "diagnostics"))]
pub fn switched(switch: &str) -> Option<bool> {
    ab::pick(switch)
}

/// What the frame is at (`copystat::phase`), for the sampling profiler.
#[cfg(all(windows, feature = "diagnostics"))]
pub fn frame_phase() -> u32 {
    copystat::phase()
}
/// What the side that maps the title's physical pages (`xmem`) says of them,
/// printed with the memory lines of diagnostics builds.
static TITLE_MEMORY_REPORT: std::sync::OnceLock<fn() -> String> = std::sync::OnceLock::new();

/// Sets the line [`TITLE_MEMORY_REPORT`] prints (the first setting stays).
pub fn set_title_memory_report(report: fn() -> String) {
    let _ = TITLE_MEMORY_REPORT.set(report);
}

#[cfg(all(windows, feature = "diagnostics"))]
fn title_memory_report() -> Option<String> {
    TITLE_MEMORY_REPORT.get().map(|report| report())
}


/// Frames the title has begun (its frame waits that ended), for logs.
pub fn frames_begun() -> u64 {
    frame::current()
}
#[cfg(windows)]
pub use cardonly::title_memory_protecting;
#[cfg(windows)]
pub use inplace::{title_memory_freeing, title_memory_section, title_memory_section_gone, title_memory_view};
#[cfg(windows)]
pub use shadow::title_memory_write_combined;
pub use declared::title_memory_declared;
#[cfg(windows)]
pub use watch::{
    kernel_writing, title_memory_allocated, title_memory_freed, title_memory_unwatched, title_memory_reading, title_memory_remapped,
    title_memory_remapping, title_memory_splitting, title_memory_unmapping, title_memory_written,
    filled as title_memory_filled, writing as kernel_will_write,
};
