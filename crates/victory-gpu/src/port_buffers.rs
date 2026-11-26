//! The buffer port (`VICTORY_PORT_BUFFERS=1`, off by default): what a title
//! buffer is for, told by the place in the title's code that made it.
//! `VICTORY_PORT_BUFFERS=all` also uses the rows of the table that are
//! likely but not sure; `VICTORY_PORT_BUFFERS=look` names the buffers (by
//! every row) and says what their copies move, and changes nothing else.
//!
//! On the console every buffer is memory the CPU and the card both see, so
//! the title never says whether it will read a buffer back, and the layer
//! watches: it compares what shaders may have written, fetches it and lands
//! it in title memory in case the title reads it (`crate::shadow`), and
//! learns from frames of watching which copies only shaders write
//! (`crate::cardonly`). The title's own code knows from the start.
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1; the reading is in
//! `victory_loader::buffer_sites`): every buffer resource is made by one
//! function (image +0x6dc20, the device call at +0x6dd85) from the title's
//! own buffer object, whose usage word says what the buffer is bound as
//! (0x80: shaders may write it), and that function is reached through a
//! handful of factories from the places that decide what to make: each
//! passes its usage as a constant.
//!
//! The launcher hands over the rows of the loader's table whose bytes are the
//! image's ([`adopt`]). A buffer the title makes is looked up by the return
//! addresses of its creation ([`crate::callers`]): if one of them is a row's,
//! and the buffer's length and the usage word of the title's object are what
//! the row says (where it says), the buffer has the row's [`Kind`] for as long
//! as it lives. The usage word is read from the title's object only when the
//! creation returns to the one place whose code was compared (the pointer's
//! place the title passes is +0x20 of its object there, and nowhere else is
//! that known).
//!
//! A buffer can also be named by the name the title gives it (`SetName`,
//! [`named`]): the libraries the title ships name their own resources (its
//! upscaler's scratch buffer is `FSR4UPSCALER_ScratchBuffer`). Only a
//! committed buffer with unordered access is looked up by name: one whose
//! memory the layer gave, not one at an address of the title's. If the title
//! maps a buffer the table calls shaders-only ([`mapped`]: it asks for a CPU
//! pointer to it), the buffer is taken as written by both sides from then on.
//!
//! What the kinds are used for: with `1`, the copy of a [`Kind::ShadersOnly`]
//! buffer is card-only from the first time shaders are declared to write it
//! (`crate::cardonly`: what they write there is not compared, fetched or
//! landed, and nothing of the CPU's side goes up over it), instead of after
//! frames of watching. What that risks is `crate::cardonly`'s to say: if a
//! row is wrong and the title's CPU does read such a buffer, it reads stale
//! bytes, unless the copy's title memory is closed to it (the tripwire of
//! branch `fast/traffic2`, which this is to be put under once it is merged:
//! there the row is what `cardonly::wanted` asks instead of counting frames).
//! A buffer no row names, or one two rows name differently, is
//! [`Kind::Unknown`] and treated as every buffer was before. Without the
//! switch no stack is walked, nothing of the title's is read and nothing is
//! kept.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock};

/// What the switch asks: nothing (0), to name the buffers and say what their
/// copies move (1: `look`), to act on the rows that are sure (2: `1`), or on
/// the likely ones too (3: `all`).
fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    // Read once, here: the switch of the buffer port.
    *MODE.get_or_init(|| mode_of(&std::env::var("VICTORY_PORT_BUFFERS").unwrap_or_default()))
}

fn mode_of(text: &str) -> u8 {
    match text.trim() {
        "1" => 2,
        t if t.eq_ignore_ascii_case("all") => 3,
        t if t.eq_ignore_ascii_case("look") => 1,
        _ => 0,
    }
}

/// Whether the buffer port is asked for (to look, or to act).
pub fn on() -> bool {
    mode() != 0
}

/// Whether the rows that are likely but not sure are used too (`all`, and
/// `look`, which only says what they would name).
pub fn likely_too() -> bool {
    matches!(mode(), 1 | 3)
}

/// Whether the copies of buffers the table calls shaders-only are to be
/// card-only (`crate::cardonly`).
pub(crate) fn acting() -> bool {
    mode() >= 2 && working()
}

/// How often the set of known buffers changed: who keeps something made
/// from [`alive`] makes it anew when this moves.
static VERSION: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn version() -> u64 {
    VERSION.load(Relaxed)
}

/// What a buffer is for (`victory_loader::buffer_sites::Kind`, the same
/// numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Not known: as before.
    Unknown = 0,
    /// Shaders write it, the title's CPU never reads it.
    ShadersOnly = 1,
    /// The title's CPU writes it, shaders only read it.
    CpuWrites = 2,
    /// Both write, or the CPU reads what shaders wrote.
    Both = 3,
}

impl Kind {
    /// The kind of that number; an unknown number is [`Kind::Unknown`].
    pub fn of(number: u8) -> Kind {
        match number {
            1 => Kind::ShadersOnly,
            2 => Kind::CpuWrites,
            3 => Kind::Both,
            _ => Kind::Unknown,
        }
    }
}

/// A row of the table as the launcher hands it over: a creation whose stack
/// holds the return address `returns` (an offset in the title's image), of a
/// buffer of `len` bytes (0: any) whose title object's usage word has every
/// bit of `usage` (0: not asked), makes a buffer of `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub returns: usize,
    pub len: u64,
    pub usage: u16,
    pub kind: Kind,
}

/// A buffer the title names `name` (`SetName`) is of `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Named {
    pub name: &'static str,
    pub kind: Kind,
}

/// What the launcher handed over.
struct Table {
    /// The offset in the image the title's own buffer creation returns to
    /// (its call of the device), if that code is as expected: there the
    /// resource pointer's place is +[`OBJECT_OUT`] of the title's buffer
    /// object.
    creator: Option<usize>,
    rules: Vec<Rule>,
    names: Vec<Named>,
}

static TABLE: OnceLock<Table> = OnceLock::new();

/// Where the title's buffer object keeps its resource pointer, and its usage
/// word (read at image +0x6dc20: `lea rbx, [rsi+20h]`, `movzx ebp, word ptr
/// [rcx+0Eh]`; both are among the bytes the loader compares).
const OBJECT_OUT: usize = 0x20;
const OBJECT_USAGE: usize = 0x0e;

/// Told by the launcher before the title runs (and after
/// [`crate::callers::title_image`]): where the title's buffer creation
/// returns to if its code is as expected, the rows of the table that are
/// this image's, and the names. The first telling stays.
pub fn adopt(creator: Option<usize>, rules: Vec<Rule>, names: Vec<Named>) {
    let (n, named) = (rules.len(), names.len());
    if TABLE.set(Table { creator, rules, names }).is_ok() && on() {
        tracing::warn!(
            rules = n,
            names = named,
            creator = ?creator.map(|c| format!("title+{c:#x}")),
            "buffer port (VICTORY_PORT_BUFFERS): buffers the title makes through {n} known places of its code, or gives one of {named} known names, are taken to be \
             what those make{}",
            if mode() >= 2 {
                "; the copies of those it makes for shaders alone are card-only from their first shader write (what shaders write there is not fetched or landed)"
            } else {
                "; nothing else changes (look)"
            }
        );
    }
}

/// Whether buffers are looked up: asked for, and there is a table and an
/// image to read return addresses against.
fn working() -> bool {
    static WORKING: OnceLock<bool> = OnceLock::new();
    // (The launcher tells both before the title's first instruction runs.)
    *WORKING.get_or_init(|| on() && TABLE.get().is_some_and(|t| !t.rules.is_empty() || !t.names.is_empty()) && crate::callers::title().is_some())
}

/// Return addresses of a creation looked at: the device's method is called
/// by the title's buffer creation, that by a factory, and that by the code
/// that knows what it makes.
pub(crate) const DEPTH: usize = 8;

/// The kind `rules` give a buffer of `len` bytes made from `stack` (offsets
/// in the title's image, innermost first; 0 where a frame is not the
/// title's), whose title object has the usage word `usage` if that could be
/// read. Rows that disagree leave it unknown, and say so (`true`).
pub(crate) fn kind_of(rules: &[Rule], stack: &[usize], len: u64, usage: Option<u16>) -> (Kind, bool) {
    let mut found = Kind::Unknown;
    let fits = |r: &&Rule| {
        r.returns != 0 && (r.len == 0 || r.len == len) && (r.usage == 0 || usage.is_some_and(|u| u & r.usage == r.usage)) && stack.contains(&r.returns)
    };
    for rule in rules.iter().filter(fits) {
        if found != Kind::Unknown && found != rule.kind {
            return (Kind::Unknown, true);
        }
        found = rule.kind;
    }
    (found, false)
}

/// The usage word of the title's buffer object whose resource pointer goes
/// to `out`, if the creation returns to the title's own buffer creation
/// (`stack[0]`, an image offset, is `creator`) and the word can be read.
fn usage_at(creator: Option<usize>, stack: &[usize], out: usize, read: impl Fn(usize) -> Option<u16>) -> Option<u16> {
    let creator = creator?;
    if stack.first() != Some(&creator) || out < 0x1_0000 {
        return None;
    }
    read(out - OBJECT_OUT + OBJECT_USAGE)
}

/// The buffers alive that a row names, by start and bytes: kind, resource.
static KNOWN: RwLock<BTreeMap<(u64, u64), (Kind, usize)>> = RwLock::new(BTreeMap::new());
/// The buffers alive that may yet be named by the title or mapped by it, by
/// resource: start, bytes, and whether the title mapped it. Committed ones
/// with unordered access (a name may come), and every one the table calls
/// shaders-only (a `Map` may come).
static WATCHED: RwLock<BTreeMap<usize, (u64, u64, bool)>> = RwLock::new(BTreeMap::new());
/// Whether [`WATCHED`] ever held one.
static WATCHED_ANY: AtomicBool = AtomicBool::new(false);

fn watch(resource: usize, start: u64, len: u64) {
    let mut watched = WATCHED.write().unwrap_or_else(|e| e.into_inner());
    if watched.len() < MOST || watched.contains_key(&resource) {
        // (A buffer watched for a name and then named by a row keeps what is known of its mapping.)
        let mapped = watched.get(&resource).is_some_and(|w| w.0 == start && w.1 == len && w.2);
        watched.insert(resource, (start, len, mapped));
        WATCHED_ANY.store(true, Relaxed);
    }
}
/// Whether [`KNOWN`] ever held one (one load on the paths that ask).
static ANY: AtomicBool = AtomicBool::new(false);
/// The most buffers kept; more are left unknown and counted.
const MOST: usize = 4096;

/// Since the start: buffers made while working; of them shaders-only, CPU
/// writes, both; their bytes (three); named by rows that disagree; not kept
/// for room; named by the title's own name; shaders-only ones the title
/// mapped (taken as both since).
static STATS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

fn known() -> std::sync::RwLockWriteGuard<'static, BTreeMap<(u64, u64), (Kind, usize)>> {
    KNOWN.write().unwrap_or_else(|e| e.into_inner())
}

/// Keeps `kind` for the buffer `resource` at `start` of `len` bytes.
fn keep(map: &mut BTreeMap<(u64, u64), (Kind, usize)>, resource: usize, start: u64, len: u64, kind: Kind, most: usize) -> bool {
    if kind == Kind::Unknown {
        // (A buffer made before at the same bytes is not this one.)
        map.remove(&(start, len));
        return false;
    }
    if map.len() >= most && !map.contains_key(&(start, len)) {
        return false;
    }
    map.insert((start, len), (kind, resource));
    true
}

/// The title made the buffer `resource` at `start` of `len` bytes and wants
/// its pointer put at `out` (called under its creation method, on the
/// title's thread). `nameable`: a committed buffer with unordered access.
pub(crate) fn created(resource: usize, start: u64, len: u64, out: usize, nameable: bool) {
    if !working() {
        return;
    }
    let Some(table) = TABLE.get() else {
        return;
    };
    if nameable && !table.names.is_empty() {
        watch(resource, start, len);
    }
    let stack = crate::callers::outside::<DEPTH>().map(|at| crate::callers::in_title(at).unwrap_or(0));
    let usage = usage_at(table.creator, &stack, out, |at| {
        let mut word = [0u8; 2];
        crate::host::read_into(at as *const u8, &mut word).then(|| u16::from_le_bytes(word))
    });
    let (kind, disagree) = kind_of(&table.rules, &stack, len, usage);
    if kind != Kind::Unknown
        && let Some(rule) = table.rules.iter().find(|r| r.kind == kind && r.returns != 0 && stack.contains(&r.returns))
    {
        place(start, len, Place::At(rule.returns));
    }
    STATS[0].fetch_add(1, Relaxed);
    if disagree {
        STATS[7].fetch_add(1, Relaxed);
    }
    let kept = {
        let mut map = known();
        let before = map.len();
        let kept = keep(&mut map, resource, start, len, kind, MOST);
        if kept || map.len() != before {
            VERSION.fetch_add(1, Relaxed);
        }
        kept
    };
    if kind == Kind::Unknown {
        return;
    }
    if !kept {
        STATS[8].fetch_add(1, Relaxed);
        return;
    }
    if kind == Kind::ShadersOnly {
        watch(resource, start, len);
    }
    count(kind, len);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 64 {
        tracing::info!(
            buffer = format_args!("{start:#x}+{len:#x}"),
            ?kind,
            usage = ?usage.map(|u| format!("{u:#x}")),
            "buffer port: a buffer made at a known place of the title's code"
        );
    }
}

fn count(kind: Kind, len: u64) {
    ANY.store(true, Relaxed);
    STATS[kind as usize].fetch_add(1, Relaxed);
    STATS[3 + kind as usize].fetch_add(len, Relaxed);
}

/// The kind `names` give a buffer the title names `name`.
fn kind_named(names: &[Named], name: &str) -> Kind {
    names.iter().find(|n| n.name == name).map_or(Kind::Unknown, |n| n.kind)
}

/// The title names the object `this` (`SetName`): if it is a committed
/// buffer with unordered access and the name is one of the table's, the
/// buffer is of that name's kind from now on.
pub(crate) fn named(this: usize, name: &str) {
    if !WATCHED_ANY.load(Relaxed) {
        return;
    }
    let Some(table) = TABLE.get() else {
        return;
    };
    let kind = kind_named(&table.names, name);
    if kind == Kind::Unknown {
        return;
    }
    let Some((start, len, mapped)) = WATCHED.read().unwrap_or_else(|e| e.into_inner()).get(&this).copied() else {
        return;
    };
    // Mapped before it was named: the title has a CPU pointer to it.
    let kind = if mapped && kind == Kind::ShadersOnly { Kind::Both } else { kind };
    {
        let mut map = known();
        // A row by place said otherwise: not sure, so unknown.
        if map.get(&(start, len)).is_some_and(|k| k.1 == this && k.0 != kind) {
            map.remove(&(start, len));
            VERSION.fetch_add(1, Relaxed);
            STATS[7].fetch_add(1, Relaxed);
            return;
        }
        if !keep(&mut map, this, start, len, kind, MOST) {
            STATS[8].fetch_add(1, Relaxed);
            return;
        }
        VERSION.fetch_add(1, Relaxed);
    }
    place(start, len, Place::Named(table.names.iter().find(|n| n.name == name).map_or("?", |n| n.name)));
    count(kind, len);
    STATS[9].fetch_add(1, Relaxed);
    tracing::info!(buffer = format_args!("{start:#x}+{len:#x}"), ?kind, name, "buffer port: a buffer the title names with a known name");
}

/// The title maps the resource `this` (`Map`): it asks for a CPU pointer to
/// it. A buffer the table calls shaders-only is taken as written by both
/// sides from now on.
pub(crate) fn mapped(this: usize) {
    if !WATCHED_ANY.load(Relaxed) {
        return;
    }
    let Some((start, len, before)) = WATCHED.read().unwrap_or_else(|e| e.into_inner()).get(&this).copied() else {
        return;
    };
    if before {
        return;
    }
    if let Some(w) = WATCHED.write().unwrap_or_else(|e| e.into_inner()).get_mut(&this) {
        w.2 = true;
    }
    let mut map = known();
    if let Some(k) = map.get_mut(&(start, len))
        && k.1 == this
        && k.0 == Kind::ShadersOnly
    {
        k.0 = Kind::Both;
        VERSION.fetch_add(1, Relaxed);
        STATS[10].fetch_add(1, Relaxed);
        tracing::warn!(
            buffer = format_args!("{start:#x}+{len:#x}"),
            "buffer port: the title maps a buffer its table calls shaders-only: taken as written by both sides from now on (the row or the name is wrong for this buffer)"
        );
    }
}

/// The title released the buffer `resource` at `start` of `len` bytes.
pub(crate) fn released(resource: usize, start: u64, len: u64) {
    if WATCHED_ANY.load(Relaxed) {
        WATCHED.write().unwrap_or_else(|e| e.into_inner()).remove(&resource);
    }
    if !ANY.load(Relaxed) {
        return;
    }
    let mut map = known();
    // (Not a later buffer's at the same bytes.)
    if map.get(&(start, len)).is_some_and(|k| k.1 == resource) {
        map.remove(&(start, len));
        VERSION.fetch_add(1, Relaxed);
    }
}

/// What the buffer at `start` of `len` bytes is for, if a row named it.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn kind_at(start: u64, len: u64) -> Kind {
    if !ANY.load(Relaxed) {
        return Kind::Unknown;
    }
    KNOWN.read().unwrap_or_else(|e| e.into_inner()).get(&(start, len)).map_or(Kind::Unknown, |k| k.0)
}

/// Where the title made a buffer the port knows: the row's place in its code
/// (an image offset), or the name it gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    At(usize),
    Named(&'static str),
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Place::At(at) => write!(f, "title+{at:#x}"),
            Place::Named(name) => write!(f, "named {name}"),
        }
    }
}

/// The places of the buffers the port knows, by start and bytes (kept as
/// long as [`KNOWN`] keeps them: a buffer made again at the same bytes gets
/// its own).
static PLACES: RwLock<BTreeMap<(u64, u64), Place>> = RwLock::new(BTreeMap::new());

fn place(start: u64, len: u64, at: Place) {
    PLACES.write().unwrap_or_else(|e| e.into_inner()).insert((start, len), at);
}

/// Where the title made the buffer at `start` of `len` bytes, if the port
/// knows it (`crate::cardonly`'s lines per place).
pub(crate) fn place_at(start: u64, len: u64) -> Option<Place> {
    if !ANY.load(Relaxed) {
        return None;
    }
    PLACES.read().unwrap_or_else(|e| e.into_inner()).get(&(start, len)).copied()
}

/// Whether the title's code that made the buffer at `start` of `len` bytes
/// makes buffers shaders write and its CPU never reads.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn shaders_only(start: u64, len: u64) -> bool {
    kind_at(start, len) == Kind::ShadersOnly
}

/// The buffers alive of `kind`, as (start, end) of title memory, sorted.
#[cfg(test)]
pub(crate) fn alive(kind: Kind) -> Vec<(usize, usize)> {
    if !ANY.load(Relaxed) {
        return Vec::new();
    }
    KNOWN
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(_, k)| k.0 == kind)
        .map(|(&(start, len), _)| (start as usize, (start + len) as usize))
        .collect()
}

/// For a traffic line: what the port says of the copy of `span` (empty while
/// the port says nothing of it).
#[cfg(feature = "diagnostics")]
pub(crate) fn said(span: (u64, u64)) -> &'static str {
    match kind_at(span.0, span.1) {
        Kind::Unknown => "",
        Kind::ShadersOnly => "; buffer port: shaders write it, the CPU never reads it",
        Kind::CpuWrites => "; buffer port: the CPU writes it, shaders only read it",
        Kind::Both => "; buffer port: both sides write it",
    }
}

/// For the frame-rate line, over `frames` frames: what the table named, and
/// what of the traffic (`moved`: span, bytes up, bytes fetched) is of
/// buffers it calls shaders-only.
#[cfg(feature = "diagnostics")]
pub(crate) fn log(frames: f64, moved: impl Iterator<Item = ((u64, u64), u64, u64)>) {
    if !on() {
        return;
    }
    if !working() {
        tracing::info!("buffer port (VICTORY_PORT_BUFFERS): not working, no place of the title's code was handed over (none in the table, or their bytes differ)");
        return;
    }
    let (mut up, mut fetched, mut copies) = (0u64, 0u64, 0u64);
    for (span, u, f) in moved {
        if shaders_only(span.0, span.1) {
            up += u;
            fetched += f;
            copies += 1;
        }
    }
    let s = |i: usize| STATS[i].load(Relaxed);
    let mb = |b: u64| b as f64 / 1e6;
    tracing::info!(
        "buffer port (VICTORY_PORT_BUFFERS={}): of {} buffers made so far, {} shaders-only ({:.1} MB), {} CPU-written ({:.1} MB), {} both ({:.1} MB), {} named by rows that disagree, \
         {} not kept for room, {} of them named by the title's own name, {} shaders-only ones mapped by the title and taken as both since; {} alive now; per frame the copies \
         of {copies} shaders-only buffers had {:.2} MB fetched and {:.2} MB sent up",
        ["0", "look", "1", "all"][usize::from(mode().min(3))],
        s(0),
        s(1),
        mb(s(4)),
        s(2),
        mb(s(5)),
        s(3),
        mb(s(6)),
        s(7),
        s(8),
        s(9),
        s(10),
        KNOWN.read().unwrap_or_else(|e| e.into_inner()).len(),
        mb(fetched) / frames.max(1.0),
        mb(up) / frames.max(1.0),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: [Rule; 5] = [
        Rule { returns: 0x1000, len: 0, usage: 0, kind: Kind::ShadersOnly },
        Rule { returns: 0x2000, len: 0x1412200, usage: 0, kind: Kind::ShadersOnly },
        Rule { returns: 0x3000, len: 0, usage: 0, kind: Kind::CpuWrites },
        Rule { returns: 0x2000, len: 0x40, usage: 0, kind: Kind::Both },
        Rule { returns: 0x4000, len: 0, usage: 0x88, kind: Kind::ShadersOnly },
    ];

    /// A creation is of the kind of the row whose return address its stack
    /// holds, at any depth; a row with a length names only buffers of that
    /// length, one with a usage word only buffers whose title object has it;
    /// no row, or rows that disagree: unknown.
    #[test]
    fn a_creation_is_named_by_the_place_on_its_stack() {
        let kind = |stack: &[usize], len| kind_of(&RULES, stack, len, None);
        assert_eq!(kind(&[0x1000, 0x9000, 0, 0], 64), (Kind::ShadersOnly, false));
        assert_eq!(kind(&[0x8000, 0x9000, 0, 0x1000], 64), (Kind::ShadersOnly, false), "a wrapper or two below it");
        assert_eq!(kind(&[0x8000, 0x9000], 64), (Kind::Unknown, false));
        assert_eq!(kind(&[], 64), (Kind::Unknown, false));
        // By length: the place at 0x2000 makes a 20 MB buffer for shaders and
        // small ones both sides write; another length is not named.
        assert_eq!(kind(&[0x2000], 0x1412200), (Kind::ShadersOnly, false));
        assert_eq!(kind(&[0x2000], 0x40), (Kind::Both, false));
        assert_eq!(kind(&[0x2000], 0x80), (Kind::Unknown, false));
        // Two rows that say different things: not sure, so unknown.
        assert_eq!(kind(&[0x1000, 0x3000], 64), (Kind::Unknown, true));
        // Two rows that agree are no disagreement.
        assert_eq!(kind(&[0x1000, 0x2000], 0x1412200), (Kind::ShadersOnly, false));
        // By usage: only if the word has every bit the row says; a word that could not be read names nothing.
        assert_eq!(kind_of(&RULES, &[0x4000], 64, Some(0x88)), (Kind::ShadersOnly, false));
        assert_eq!(kind_of(&RULES, &[0x4000], 64, Some(0x189)), (Kind::ShadersOnly, false));
        assert_eq!(kind_of(&RULES, &[0x4000], 64, Some(0x08)), (Kind::Unknown, false));
        assert_eq!(kind_of(&RULES, &[0x4000], 64, Some(0x80)), (Kind::Unknown, false));
        assert_eq!(kind_of(&RULES, &[0x4000], 64, None), (Kind::Unknown, false));
        // A frame that is not the title's (0) names nothing, whatever a row holds.
        assert_eq!(kind_of(&[Rule { returns: 0, len: 0, usage: 0, kind: Kind::Both }], &[0, 0], 64, None), (Kind::Unknown, false));
        assert_eq!([0, 1, 2, 3, 4, 255].map(Kind::of), [Kind::Unknown, Kind::ShadersOnly, Kind::CpuWrites, Kind::Both, Kind::Unknown, Kind::Unknown]);
    }

    /// The usage word is read from the title's object only when the creation
    /// returns to the title's own buffer creation, whose code was compared:
    /// there the pointer's place is +0x20 of the object and the word is at
    /// +0xe. Anywhere else nothing of the title's is read.
    #[test]
    fn the_usage_word_is_read_only_at_the_compared_creation() {
        // A title buffer object: vtable, count, size word, usage 0x88, flags; the pointer's place at +0x20.
        let mut object = [0u8; 0x28];
        object[0x0e..0x10].copy_from_slice(&0x88u16.to_le_bytes());
        let out = object.as_ptr() as usize + OBJECT_OUT;
        let read = |at: usize| {
            // SAFETY: inside the test's own object (the cases below ask for nothing else).
            Some(u16::from_le_bytes(unsafe { (at as *const [u8; 2]).read_unaligned() }))
        };
        assert_eq!(usage_at(Some(0x6dd8b), &[0x6dd8b, 0x6ebb35, 0x5701e63], out, read), Some(0x88));
        // Another caller of the device's method, no creator handed over, a
        // null place, an unreadable word: no usage.
        let never = |_: usize| -> Option<u16> { panic!("nothing is read") };
        assert_eq!(usage_at(Some(0x6dd8b), &[0x193dffe, 0x6dd8b], out, never), None);
        assert_eq!(usage_at(None, &[0x6dd8b], out, never), None);
        assert_eq!(usage_at(Some(0x6dd8b), &[], out, never), None);
        assert_eq!(usage_at(Some(0x6dd8b), &[0x6dd8b], 0, never), None);
        assert_eq!(usage_at(Some(0x6dd8b), &[0x6dd8b], out, |_| None), None);
    }

    /// What is kept is bounded, a buffer of unknown kind made at the bytes of
    /// a known one takes its place away, and a known one is never put out.
    #[test]
    fn the_kept_kinds_are_bounded_and_follow_the_buffers() {
        let mut map = BTreeMap::new();
        assert!(keep(&mut map, 1, 0x1000, 0x100, Kind::ShadersOnly, 2));
        assert!(keep(&mut map, 2, 0x2000, 0x100, Kind::CpuWrites, 2));
        assert!(!keep(&mut map, 3, 0x3000, 0x100, Kind::ShadersOnly, 2), "no room: left unknown");
        assert_eq!(map.len(), 2);
        // The same bytes again, by another resource and of another kind: replaced, not added.
        assert!(keep(&mut map, 4, 0x2000, 0x100, Kind::Both, 2));
        assert_eq!(map[&(0x2000, 0x100)], (Kind::Both, 4));
        // A buffer nothing names at a known one's bytes: those bytes are unknown now.
        assert!(!keep(&mut map, 5, 0x1000, 0x100, Kind::Unknown, 2));
        assert!(!map.contains_key(&(0x1000, 0x100)));
        assert!(keep(&mut map, 6, 0x3000, 0x100, Kind::ShadersOnly, 2), "room again");
    }

    #[test]
    fn the_switch_is_off_looks_or_acts() {
        assert_eq!(["", "0", "yes", "2", " look ", "LOOK", "1", " 1\n", "all", " ALL "].map(mode_of), [0, 0, 0, 0, 1, 1, 2, 2, 3, 3]);
    }

    /// A name names a buffer only if it is the table's name exactly.
    #[test]
    fn a_buffer_is_named_by_the_titles_own_name() {
        let names = [Named { name: "FSR4UPSCALER_ScratchBuffer", kind: Kind::ShadersOnly }];
        assert_eq!(kind_named(&names, "FSR4UPSCALER_ScratchBuffer"), Kind::ShadersOnly);
        assert_eq!(kind_named(&names, "FSR4UPSCALER_ScratchBuffer2"), Kind::Unknown);
        assert_eq!(kind_named(&names, "fsr4upscaler_scratchbuffer"), Kind::Unknown);
        assert_eq!(kind_named(&names, ""), Kind::Unknown);
        assert_eq!(kind_named(&[], "FSR4UPSCALER_ScratchBuffer"), Kind::Unknown);
    }

    /// Off (the default): nothing is known of any buffer and creations walk
    /// no stack.
    #[test]
    fn off_by_default() {
        if std::env::var_os("VICTORY_PORT_BUFFERS").is_none() {
            assert!(!on() && !working() && !acting() && !likely_too());
            created(1, 0x1000, 0x100, 0, true);
            named(1, "FSR4UPSCALER_ScratchBuffer");
            mapped(1);
            assert_eq!(kind_at(0x1000, 0x100), Kind::Unknown);
            assert!(!shaders_only(0x1000, 0x100));
            assert!(alive(Kind::ShadersOnly).is_empty());
        }
    }
}
