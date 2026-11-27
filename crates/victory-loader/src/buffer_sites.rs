//! The buffer port's table (`VICTORY_PORT_BUFFERS=1`, read in `victory-gpu`'s
//! `port_buffers`): the places in the title's code that make its buffers,
//! and what each makes.
//!
//! On the console every buffer is memory the CPU and the card both see, so
//! its Direct3D is never told whether the title will read a buffer back. The
//! title's own code knows what it makes each buffer for.
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1, image offsets; read
//! with `tools/title/dis.py`, the notes are `re_notes/creators.md`):
//!
//! - Every buffer resource is made by one function, +0x6dc20, from the
//!   title's own buffer object (`rcx`): element count at +8, element size in
//!   the low 12 bits of the word at +0xc, a **usage** word at +0xe, memory
//!   flags at +0x10. It allocates the memory itself (+0x2474690: one of two
//!   allocators by bits 0-1 of the memory flags) unless the caller brings
//!   it, builds a buffer description (flag "allow unordered access" if usage
//!   has 0x80) and calls device slot 0x428 (a resource at an address) at
//!   +0x6dd85, with the place for the resource's pointer = object + 0x20. No
//!   other code of the image calls a creation method of the device for a
//!   buffer, and none calls the committed or placed creation at all.
//! - The usage word's low byte is D3D11's bind flags: 0x01 vertex buffer,
//!   0x02 index buffer, 0x04 constant buffer, 0x08 shader resource, 0x80
//!   unordered access (derived from what +0x6dc20, the object allocators and
//!   the texture creation +0x193de10 do with each bit).
//! - +0x6dc20 is reached through the thunk +0x4ec54f0 from factories:
//!   +0x6ebaa0 (ORs 0x80 into the usage: 268 call sites), +0xad0ad0 (87),
//!   +0xb69420 (an object in place: 43), +0x2477fe0 (from a template: 1) and
//!   the placement constructor of buffers that come in loaded resources
//!   (+0x4ec5430). The callers of the factories pass the usage as a
//!   constant: they are the places that decide what kind of buffer is made.
//!
//! A row here names such a place by the address its call of the factory
//! returns to, with the bytes of the call and of the arguments before it,
//! and says what the buffers made there are for ([`Kind`]) and what that
//! rests on. Nothing of the title is changed: the rows are only compared
//! ([`check`]). A row whose bytes are not the image's is left out and said
//! so (another build of the title), and the layer then treats buffers made
//! there as it treats every buffer it knows nothing of. If the code of
//! +0x6dc20 itself is not as expected ([`CREATOR`]), the layer is not told
//! where the title's buffer object is, and rows that ask for a usage word
//! name nothing.
//!
//! How the rows were found: `VICTORY_BUFFER_SITES=1` (`victory-gpu`'s
//! `bufsites`) records the call stack of every buffer the title makes and
//! sums the bus traffic of the copies per place.

/// What a buffer is for, as far as the code that makes it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Not known: treated as every buffer was before.
    Unknown = 0,
    /// Shaders write it and the title's CPU never reads it: its bytes can
    /// stay on the card.
    ShadersOnly = 1,
    /// The title's CPU writes it and shaders only read it: nothing a shader
    /// is declared to write there needs to come back.
    CpuWrites = 2,
    /// Both sides write it, or the CPU reads what shaders wrote: as before.
    Both = 3,
}

/// Bytes of the image that must be as expected: where they start, and what
/// they are.
pub type Window = (usize, &'static [u8]);

/// The title's own buffer creation: where its call of the device returns to,
/// and the code that shows the layout the layer relies on there.
#[derive(Clone, Copy, Debug)]
pub struct Creator {
    /// The image offset the device call returns to.
    pub returns: usize,
    pub windows: &'static [Window],
}

/// +0x6dc20 of game_scarlett_master.exe 1.0.2.1: the usage word is at +0xe of
/// the object in `rcx` (kept in `rsi`), the pointer's place is `rsi + 0x20`,
/// and it is what the device call at +0x6dd85 gets as its last argument.
pub const CREATOR: Creator = Creator {
    returns: 0x6dd8b,
    windows: &[
        // movzx eax, word [rcx+0Ch] ; movzx ebp, word [rcx+0Eh] ; mov rbx, rdx ; mov rsi, rcx ;
        // and eax, 0FFFh ; imul eax, [rcx+8]
        (0x6dc2f, &[0x0f, 0xb7, 0x41, 0x0c, 0x0f, 0xb7, 0x69, 0x0e, 0x48, 0x89, 0xd3, 0x48, 0x89, 0xce, 0x25, 0xff, 0x0f, 0x00, 0x00, 0x0f, 0xaf, 0x41, 0x08]),
        // mov rcx, rsi ; lea rbx, [rsi+20h]
        (0x6dd10, &[0x48, 0x89, 0xf1, 0x48, 0x8d, 0x5e, 0x20]),
        // mov rax, [rcx] ; lea r8, [the resource interface id] ; mov r9d, -1 ; mov [rsp+30h], rbx ;
        // mov qword [rsp+20h], 0 ; mov [rsp+28h], r8 ; lea r8, [rsp+50h] ; call [rax+428h]
        (
            0x6dd5d,
            &[
                0x48, 0x8b, 0x01, 0x4c, 0x8d, 0x05, 0x29, 0xc9, 0x38, 0x06, 0x41, 0xb9, 0xff, 0xff, 0xff, 0xff, 0x48, 0x89, 0x5c, 0x24, 0x30, 0x48, 0xc7, 0x44, 0x24, 0x20, 0x00, 0x00,
                0x00, 0x00, 0x4c, 0x89, 0x44, 0x24, 0x28, 0x4c, 0x8d, 0x44, 0x24, 0x50, 0xff, 0x90, 0x28, 0x04, 0x00, 0x00,
            ],
        ),
    ],
};

/// A place in the title that makes buffers of one kind.
#[derive(Clone, Copy, Debug)]
pub struct Site {
    /// The image offset a creation made through this place returns to: the
    /// instruction after its call of a factory.
    pub returns: usize,
    /// The bytes compared: they end with the call that returns to `returns`.
    pub window: Window,
    /// The buffer's bytes if the place makes others too (0: any length).
    pub len: u64,
    /// The bits the usage word of the title's buffer object must have (0: not
    /// asked).
    pub usage: u16,
    pub kind: Kind,
    /// Whether the kind is sure. A row that is only likely is used with
    /// `VICTORY_PORT_BUFFERS=all` (and shown by `look`), not with `1`.
    pub sure: bool,
    /// What is made here, and what the kind rests on.
    pub what: &'static str,
    pub evidence: &'static str,
}

/// A buffer the title's own code names (`SetName`): the libraries it ships
/// name their resources. Nothing of the image is compared for these: the name
/// is what the title says at run time. The layer looks only committed
/// buffers with unordered access up by name.
#[derive(Clone, Copy, Debug)]
pub struct Named {
    pub name: &'static str,
    pub kind: Kind,
    pub what: &'static str,
    pub evidence: &'static str,
}

/// The names of game_scarlett_master.exe 1.0.2.1 and the libraries beside it.
pub const NAMES: &[Named] = &[Named {
    name: "FSR4UPSCALER_ScratchBuffer",
    kind: Kind::ShadersOnly,
    what: "the scratch buffer of the title's upscaler library (20.1 MB at this console model's size): what its network's layers write and read on the card",
    evidence: "read in run creators-0: made as a committed buffer in a default heap with unordered access, initial state unordered access, by the upscaler's library \
               (called from title+0x28ef2d1), and named so by it; 21 MB a frame fetched, nothing ever sent up. Run readers-1: its pages were touched by the layer's own \
               copies alone in 400 frames. Run cardauto-s-1: card-only with its title memory closed, nothing touched it. The layer gave its memory: the title has no \
               address of its own for it, and a `Map` of it takes the kind away. Sure.",
}];

/// What became of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The image's bytes are the row's: it is used.
    Same,
    /// They are not: left out (another build of the title).
    Differs,
    /// The row does not lie in the image, or its window does not end where
    /// it returns to: left out.
    Outside,
}

fn window_in(image: &[u8], (at, bytes): Window) -> Checked {
    match at.checked_add(bytes.len()) {
        Some(end) if !bytes.is_empty() && end <= image.len() => {
            if image[at..end] == *bytes { Checked::Same } else { Checked::Differs }
        }
        _ => Checked::Outside,
    }
}

/// Compares `sites` with `image` (the mapped image's bytes from its base).
pub fn check_in(image: &[u8], sites: &[Site]) -> Vec<Checked> {
    sites
        .iter()
        .map(|site| {
            // The call that returns to `returns` is the window's end.
            if site.window.0.checked_add(site.window.1.len()) != Some(site.returns) {
                return Checked::Outside;
            }
            window_in(image, site.window)
        })
        .collect()
}

/// Whether the title's buffer creation is as `creator` says in `image`.
pub fn creator_in(image: &[u8], creator: &Creator) -> Checked {
    // The device call is the last window's end.
    let ends = creator.windows.last().and_then(|w| w.0.checked_add(w.1.len()));
    if ends != Some(creator.returns) {
        return Checked::Outside;
    }
    creator.windows.iter().map(|&w| window_in(image, w)).find(|c| *c != Checked::Same).unwrap_or(Checked::Same)
}

/// What [`check`] found.
#[derive(Clone, Debug)]
pub struct Found {
    /// Where the title's buffer creation returns to, if its code is as
    /// expected.
    pub creator: Option<usize>,
    /// The rows that are the image's.
    pub sites: Vec<Site>,
}

/// Compares `creator` and `sites` with the image of `size` bytes mapped at
/// `base` and says what became of each.
///
/// # Safety
/// The image is mapped at `base` for `size` bytes, readable.
pub unsafe fn check(base: usize, size: usize, creator: &Creator, sites: &[Site]) -> Found {
    // SAFETY: the caller's mapped image.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let made = creator_in(image, creator);
    match made {
        Checked::Same => {
            tracing::info!(returns = format_args!("{:#x}", creator.returns), "buffer port: the title's buffer creation is as expected (VICTORY_PORT_BUFFERS)")
        }
        _ => tracing::warn!(
            returns = format_args!("{:#x}", creator.returns),
            ?made,
            "buffer port: the title's buffer creation is not the code expected (another build?): its buffer objects are not read"
        ),
    }
    let mut same = Vec::new();
    for (site, checked) in sites.iter().zip(check_in(image, sites)) {
        let at = format_args!("{:#x}", site.returns);
        match checked {
            Checked::Same => {
                tracing::info!(returns = %at, kind = ?site.kind, len = site.len, what = site.what, "buffer port: a place of the title that makes buffers is as expected (VICTORY_PORT_BUFFERS)");
                same.push(*site);
            }
            Checked::Differs => {
                tracing::warn!(returns = %at, what = site.what, "buffer port: left out, the title's bytes there are not the ones expected (another build?)")
            }
            Checked::Outside => tracing::warn!(returns = %at, what = site.what, "buffer port: left out, the place does not lie in the image"),
        }
    }
    Found { creator: (made == Checked::Same).then_some(creator.returns), sites: same }
}

/// The places of game_scarlett_master.exe 1.0.2.1 (image offsets).
///
/// Each row: what the creating code was read to do, what a run showed
/// (`VICTORY_BUFFER_SITES`, `VICTORY_READ_SITES`), and how sure the kind is.
/// A place whose kind is not sure is not here: it stays unknown.
pub const SITES: &[Site] = &[
    // +0x5701e00, first buffer: `count = size(level) >> 2` (size from
    // +0xcbd480: 45 MiB at the level this console model runs), element 4
    // bytes, no initial data, usage 88h.
    Site {
        returns: 0x5701e63,
        // mov ebp, 88h ; mov edx, 4 ; mov r8b, 1 ; xor r9d, r9d ; mov esi, eax ; mov byte [rsp+30h], 27h ;
        // mov ecx, edi ; mov [rsp+38h], bl ; mov [rsp+28h], bl ; mov [rsp+20h], ebp ; mov [rsp+40h], r10 ;
        // call +0x6ebaa0
        window: (
            0x5701e34,
            &[
                0xbd, 0x88, 0x00, 0x00, 0x00, 0xba, 0x04, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x89, 0xc6, 0xc6, 0x44, 0x24, 0x30, 0x27, 0x89, 0xf9, 0x88, 0x5c, 0x24,
                0x38, 0x88, 0x5c, 0x24, 0x28, 0x89, 0x6c, 0x24, 0x20, 0x4c, 0x89, 0x54, 0x24, 0x40, 0xe8, 0x3d, 0x9c, 0xfe, 0xfa,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the 45 MiB buffer of 4-byte elements kept at +0x7c177f0 (two halves used in turn by compute passes)",
        evidence: "read: made without initial data, shader resource and unordered access; of the 21 loads of its pointer in the image none takes the object's CPU address \
                   (+0x18): they read its size and view and hand it to the context's methods. Runs: no title instruction read or wrote its pages in 40 + 400 frames, \
                   with every other view guarded (traffic-s-reads, readers-1); 7-9.5 MB a frame fetched, nothing sent up. Sure of the kind as far as that goes: not proven \
                   for code that reaches the memory otherwise.",
    },
    // +0x5701e00, second buffer: `count(level)` elements (+0xcbd460: 150,000)
    // of 24h bytes, no initial data, usage 88h.
    Site {
        returns: 0x5701ec7,
        // mov ecx, esi ; mov edx, 24h ; mov r8b, 1 ; xor r9d, r9d ; mov [rsp+38h], bl ; mov [rsp+28h], bl ;
        // mov [rsp+20h], ebp ; mov byte [rsp+30h], 2Dh ; mov rax, [+0x7c177e0] ; mov [rsp+40h], rax ; call +0x6ebaa0
        window: (
            0x5701e98,
            &[
                0x89, 0xf1, 0xba, 0x24, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x88, 0x5c, 0x24, 0x38, 0x88, 0x5c, 0x24, 0x28, 0x89, 0x6c, 0x24, 0x20, 0xc6, 0x44, 0x24,
                0x30, 0x2d, 0x48, 0x8b, 0x05, 0x23, 0x59, 0x51, 0x02, 0x48, 0x89, 0x44, 0x24, 0x40, 0xe8, 0xd9, 0x9b, 0xfe, 0xfa,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the buffer of 150,000 records of 36 bytes kept at +0x7c177e0 (5.4 MB)",
        evidence: "read: made beside the 45 MiB one, the same way; of the 16 loads of its pointer none takes the CPU address. Runs: no title instruction read its pages in \
                   60 + 400 frames; the one writer seen near it (+0x5384ff5) writes behind its end, into a neighbour that shares its last page (readers-1); 1.9-2.4 MB a \
                   frame fetched, nothing sent up. Sure as the first.",
    },
    // +0xcd0da0: two buffers of `tiles * 416` elements of 4 bytes, where tiles
    // is the screen's width and height in 32-pixel tiles (rounded up), no
    // initial data, usage 88h: a list of 416 words for every screen tile.
    Site {
        returns: 0xcd0e68,
        // mov ebx, 88h ; mov edx, 4 ; mov r8b, 1 ; xor r9d, r9d ; mov [rsp+38h], r15b ; mov [rsp+30h], r14b ;
        // mov [rsp+28h], dil ; mov [rsp+20h], ebx ; call +0x6ebaa0
        window: (
            0xcd0e40,
            &[
                0xbb, 0x88, 0x00, 0x00, 0x00, 0xba, 0x04, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x44, 0x88, 0x7c, 0x24, 0x38, 0x44, 0x88, 0x74, 0x24, 0x30, 0x40, 0x88,
                0x7c, 0x24, 0x28, 0x89, 0x5c, 0x24, 0x20, 0xe8, 0x38, 0xac, 0xa1, 0xff,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the first per-tile list (416 words for each 32-pixel screen tile; 1.5 MB at this console model's size), kept at +0x8fdc538",
        evidence: "read: made without initial data, shader resource and unordered access; of the 7 loads of its pointer in the image none takes the object's CPU address: \
                   they take its view or release it. Runs: no title instruction read or wrote its pages in 60 + 400 frames (reads2-s, readers-1), it has no other \
                   view; 1.2-1.5 MB a frame fetched, nothing sent up (creators-0). Sure as far as that goes.",
    },
    Site {
        returns: 0xcd0eee,
        // mov edx, 4 ; mov r8b, 1 ; xor r9d, r9d ; mov [rsp+40h], rax ; mov [rsp+38h], r15b ; mov [rsp+30h], r14b ;
        // mov [rsp+28h], dil ; mov [rsp+20h], ebx ; call +0x6ebaa0
        window: (
            0xcd0ec6,
            &[
                0xba, 0x04, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x48, 0x89, 0x44, 0x24, 0x40, 0x44, 0x88, 0x7c, 0x24, 0x38, 0x44, 0x88, 0x74, 0x24, 0x30, 0x40, 0x88,
                0x7c, 0x24, 0x28, 0x89, 0x5c, 0x24, 0x20, 0xe8, 0xb2, 0xab, 0xa1, 0xff,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the second per-tile list, made right after the first with the same count, kept at +0x8d41eb8",
        evidence: "read: as the first (6 loads of its pointer: its view, its release). Runs: as the first; in run cardauto-s-1 one of the two was card-only with its title \
                   memory closed and nothing touched it. Sure as the first.",
    },
    // +0x2473e20: the placer of the frame's transient resources. It is given
    // a list of resource objects with the first and last pass each is used
    // in, gives each a range of addresses, and pass by pass maps 64 KiB pages
    // of one pool into the ranges of the resources that begin there (taking
    // pages freed by resources whose last pass is over), then makes the
    // resource at its range through +0x131a270 (a texture or a buffer, by the
    // object's type). So two of its resources that are not used in the same
    // passes share the pool's pages, and what one holds does not outlive its
    // last pass. In run creators-0 it made 128 buffers at once (361 MB of
    // addresses), every one with unordered access: the screen-sized ones and
    // the large ones that had traffic both ways.
    Site {
        returns: 0x24740d5,
        // vmovaps [rbp-80h], xmm6 ; mov [rbp-70h], r9 ; mov [rbp-68h], rcx ; mov dword [rbp-60h], 0 ;
        // mov byte [rbp-5Ch], 0 ; mov rcx, [rax] ; sub rsp, 20h ; lea rdx, [rbp-80h] ; mov r13, r9 ; call +0x131a270
        window: (
            0x24740aa,
            &[
                0xc5, 0xf8, 0x29, 0x75, 0x80, 0x4c, 0x89, 0x4d, 0x90, 0x48, 0x89, 0x4d, 0x98, 0xc7, 0x45, 0xa0, 0x00, 0x00, 0x00, 0x00, 0xc6, 0x45, 0xa4, 0x00, 0x48, 0x8b, 0x08, 0x48,
                0x83, 0xec, 0x20, 0x48, 0x8d, 0x55, 0x80, 0x4d, 0x89, 0xcd, 0xe8, 0x9b, 0x61, 0xea, 0xfe,
            ],
        ),
        len: 0,
        usage: 0x80,
        kind: Kind::ShadersOnly,
        sure: false,
        what: "the frame's transient buffers with unordered access, placed on shared pages of a pool by the passes they are used in",
        evidence: "read: +0x2473e20 as above (the page map per pass, pages freed after a resource's last pass and taken by later ones, the lists of resources that \
                   share pages). Derived: what such a buffer holds is not kept from one use to the next, so the title's CPU has nothing to read back from it later; \
                   and bytes the layer lands for one of them show in every other that shares the pages, which the layer then sends up (the traffic both ways of the \
                   large ones). Runs: with every known view guarded the title's code read and wrote none of the sixteen fetched buffers in 400 frames (readers-1); \
                   10.5 MB fetched and 7.6 MB sent up a frame over all of run creators-0 for this place. Not sure: nothing read here rules out a pass whose data \
                   the CPU writes into such a buffer after shaders wrote it, and only the opening cutscene was run.",
    },
];

/// More places of game_scarlett_master.exe 1.0.2.1 that make buffers only
/// shaders write, read for the buffer classes: used with
/// `VICTORY_PORT_CLASSES=1` only (with `VICTORY_PORT_BUFFERS` alone the table
/// is [`SITES`], as before), and acted on as [`SITES`]' rows are.
pub const SITES_CLASSES: &[Site] = &[
    // +0xcd3b40 (the function that makes the lighting passes' buffers, 14 KB):
    // per index r14, `[+0x6b4dd78] * n` elements of the bytes of format 2Ah
    // (+0x4d9f3c0), no initial data, usage 88h, tag 2Ah; kept in the array at
    // +0x876c790, its view in the one at +0x876c7a0.
    Site {
        returns: 0xcd43e1,
        // mov al, 2Ah ; mov ecx, 88h ; mov edx, esi ; mov r8b, 1 ; xor r9d, r9d ; mov [rsp+40h], r15 ;
        // mov [rsp+38h], al ; mov al, 0FFh ; mov [rsp+20h], ecx ; mov ecx, edi ; mov [rsp+30h], al ;
        // xor eax, eax ; mov [rsp+28h], al ; call +0x6ebaa0
        window: (
            0xcd43b2,
            &[
                0xb0, 0x2a, 0xb9, 0x88, 0x00, 0x00, 0x00, 0x89, 0xf2, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x4c, 0x89, 0x7c, 0x24, 0x40, 0x88, 0x44, 0x24, 0x38, 0xb0, 0xff, 0x89, 0x4c,
                0x24, 0x20, 0x89, 0xf9, 0x88, 0x44, 0x24, 0x30, 0x31, 0xc0, 0x88, 0x44, 0x24, 0x28, 0xe8, 0xbf, 0x76, 0xa1, 0xff,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the buffers kept in the array at +0x876c790 (two of 0xa0000 bytes at this console model's size)",
        evidence: "read: made without initial data, shader resource and unordered access; every use of the array in the image (8 references and the callers of its \
                   accessor +0x50d16f0, 11 calls) reads the object's index for state tracking (+0x12), its view record to bind it (+0x28), hands it to a context \
                   method with a state code, or releases it: none takes the object's CPU address (+0x18) and none locks it. Runs: fetched only (0.96 MB a frame, \
                   nothing sent up: creators-0); with every shader-written copy guarded the title read none of this size in 400 frames (readers-auto). Sure as far \
                   as that goes: not proven for code that reaches the memory otherwise.",
    },
    // The same function, right after: `[+0x6b4dd78] * n` elements of
    // `[rbp+24h]` bytes, no initial data, usage 88h, tag 3Eh; kept in the
    // array at +0x876c920.
    Site {
        returns: 0xcd4469,
        // mov r13d, 88h ; mov r8b, 1 ; xor r9d, r9d ; mov [rsp+38h], al ; mov al, 0FFh ; mov [rsp+20h], r13d ;
        // mov [rsp+30h], al ; xor eax, eax ; mov [rsp+28h], al ; mov edx, edi ; call +0x6ebaa0
        window: (
            0xcd4441,
            &[
                0x41, 0xbd, 0x88, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x88, 0x44, 0x24, 0x38, 0xb0, 0xff, 0x44, 0x89, 0x6c, 0x24, 0x20, 0x88, 0x44, 0x24, 0x30, 0x31,
                0xc0, 0x88, 0x44, 0x24, 0x28, 0x89, 0xfa, 0xe8, 0x37, 0x76, 0xa1, 0xff,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the buffers kept in the array at +0x876c920 (two of 0x28000 bytes at this console model's size)",
        evidence: "read: as the row before (7 references and the callers of its accessor +0x53bbad0, 9 calls: the index, the view record, a context method with a \
                   state code, the release). Runs: fetched only (0.49 MB a frame: creators-0); none of this size read by the title in 400 guarded frames \
                   (readers-auto). Sure as the row before.",
    },
    // +0xccad00: `tiles * 64` elements of 4 bytes (tiles: the screen's width
    // and height in 32-pixel tiles, +0x7b4dc0 and +0x7b4d80), no initial
    // data, usage 88h, tag 2Dh; kept at +0x876f750, its view at +0x876f758.
    Site {
        returns: 0xccb6c9,
        // mov byte [rsp+30h], 2Dh ; mov dword [rsp+20h], 88h ; shl edi, 6 ; mov ecx, edi ; mov [rsp+40h], rax ; call +0x6ebaa0
        window: (
            0xccb6ad,
            &[
                0xc6, 0x44, 0x24, 0x30, 0x2d, 0xc7, 0x44, 0x24, 0x20, 0x88, 0x00, 0x00, 0x00, 0xc1, 0xe7, 0x06, 0x89, 0xf9, 0x48, 0x89, 0x44, 0x24, 0x40, 0xe8, 0xd7, 0x03, 0xa2, 0xff,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "a list of 64 words for each 32-pixel screen tile (0x39800 bytes at this console model's size), kept at +0x876f750",
        evidence: "read: made without initial data, shader resource and unordered access; the 6 references to its pointer in the image make it, release it, read \
                   its view record (+0x28) and its index. Runs: fetched only (0.43-0.46 MB a frame: creators-0, combined-s-1). Sure as the rows before.",
    },
    // +0xcd0da0, third buffer: 384,000 elements of 4 bytes, no initial data,
    // usage 88h, tag 2Ah; kept at +0x8d422d8, its view at +0x8d422e0.
    Site {
        returns: 0xcd369d,
        // mov r12d, 88h ; mov ecx, 5DC00h ; mov edx, 4 ; mov r8b, 1 ; xor r9d, r9d ; mov [rsp+40h], rax ;
        // mov byte [rsp+38h], 2Ah ; mov [rsp+30h], bl ; mov [rsp+28h], r15b ; mov [rsp+20h], r12d ; call +0x6ebaa0
        window: (
            0xcd366a,
            &[
                0x41, 0xbc, 0x88, 0x00, 0x00, 0x00, 0xb9, 0x00, 0xdc, 0x05, 0x00, 0xba, 0x04, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0x45, 0x31, 0xc9, 0x48, 0x89, 0x44, 0x24, 0x40, 0xc6,
                0x44, 0x24, 0x38, 0x2a, 0x88, 0x5c, 0x24, 0x30, 0x44, 0x88, 0x7c, 0x24, 0x28, 0x44, 0x89, 0x64, 0x24, 0x20, 0xe8, 0x03, 0x84, 0xa1, 0xff,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the buffer of 384,000 words kept at +0x8d422d8 (0x177000 bytes)",
        evidence: "read: made without initial data, shader resource and unordered access; the 29 references to its pointer in the image take its view record \
                   (+0x28) to bind it, read its index, or release it: none takes the CPU address. Runs: 0.74-0.77 MB a frame fetched; the 0.02-0.04 MB a frame \
                   sent up lie in the pages it shares with its neighbours (it is not page-aligned); no title instruction read its pages in 400 + 400 frames \
                   (readers-1, readers-auto). Sure as the rows before.",
    },
    // +0x5b03cb0: two buffers of 0x80000 elements of the bytes of a format,
    // usage 88h (r15d, set at +0x5b03d18), through the wrapper +0x1d47da0,
    // which takes the same arguments to +0x6ebaa0 (no initial data) unless
    // +0x127e8b0 says to make it through +0x2496d00; kept at +0x84062d0 and
    // +0x84062d8.
    Site {
        returns: 0x5b03f6e,
        // xor ecx, ecx ; mov edx, 80000h ; mov r8d, esi ; mov r9b, 2Ah ; mov [+0x84062c0], ax ; mov [rsp+28h], bpl ;
        // mov [rsp+20h], r15d ; mov [rsp+30h], r10 ; call +0x1d47da0
        window: (
            0x5b03f46,
            &[
                0x31, 0xc9, 0xba, 0x00, 0x00, 0x08, 0x00, 0x41, 0x89, 0xf0, 0x41, 0xb1, 0x2a, 0x66, 0x89, 0x05, 0x66, 0x23, 0x90, 0x02, 0x40, 0x88, 0x6c, 0x24, 0x28, 0x44, 0x89, 0x7c,
                0x24, 0x20, 0x4c, 0x89, 0x54, 0x24, 0x30, 0xe8, 0x32, 0x3e, 0x24, 0xfc,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the first of two buffers of 524,288 words kept at +0x84062d0 (2 MB each)",
        evidence: "read: usage 88h, no initial data on the wrapper's path to +0x6ebaa0; the references to the two pointers in the image release them, read \
                   their index, and take the view record's descriptor slot (`([view+18h] - base) >> 5`, a slot number handed to +0x4da1140): none takes the \
                   object's CPU address. Runs: one of them was card-only with its pages closed for a whole run and nothing touched it (readers-auto, \
                   0x95d8a0000+0x200000); 0.28-0.30 MB a frame fetched, nothing sent up. Sure as the rows before.",
    },
    Site {
        returns: 0x5b03fc1,
        // xor ecx, ecx ; mov edx, 80000h ; mov r8d, esi ; mov r9b, 2Ah ; mov [+0x84062e0], rax ; mov [rsp+28h], bpl ;
        // mov [rsp+20h], r15d ; mov [rsp+30h], r10 ; call +0x1d47da0
        window: (
            0x5b03f99,
            &[
                0x31, 0xc9, 0xba, 0x00, 0x00, 0x08, 0x00, 0x41, 0x89, 0xf0, 0x41, 0xb1, 0x2a, 0x48, 0x89, 0x05, 0x33, 0x23, 0x90, 0x02, 0x40, 0x88, 0x6c, 0x24, 0x28, 0x44, 0x89, 0x7c,
                0x24, 0x20, 0x4c, 0x89, 0x54, 0x24, 0x30, 0xe8, 0xdf, 0x3d, 0x24, 0xfc,
            ],
        ),
        len: 0,
        usage: 0x88,
        kind: Kind::ShadersOnly,
        sure: true,
        what: "the second of the two, kept at +0x84062d8",
        evidence: "read: as the first, made right after it by the same code. Sure as the first.",
    },
];

/// The constructor of a buffer object that came in a loaded resource
/// (title+0x4ec5430): it fixes the object's pointers up (title+0x4ec5580),
/// and hands the creation an initialiser whose memory is the object's own
/// (`[rsp+0x30] = [rsi+0x18]`), with no bytes to copy in: the buffer's bytes
/// are the resource's, read from the file. The creation returns to
/// [`Placed::returns`].
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub returns: usize,
    pub window: Window,
}

/// mov rcx, rsi ; mov [rsp+38h], rax ; mov dword [rsp+40h], 0 ; mov byte [rsp+44h], 0 ; call +0x4ec54f0
pub const PLACED: Placed = Placed {
    returns: 0x4ec5496,
    window: (
        0x4ec547c,
        &[0x48, 0x89, 0xf1, 0x48, 0x89, 0x44, 0x24, 0x38, 0xc7, 0x44, 0x24, 0x40, 0x00, 0x00, 0x00, 0x00, 0xc6, 0x44, 0x24, 0x44, 0x00, 0xe8, 0x5a, 0x00, 0x00, 0x00],
    ),
};

/// Where the creation reads the three words it translates addresses with
/// (memory in `[first, first + second)` is handed to the card at `address -
/// first + third`): `mov rax, [first]`, `mov rdx, [second]`, `add rdx,
/// [third]` at title+0x6dd27, +0x6dd33, +0x6dd48, and the image offset of the
/// first word they name.
pub const TRANSLATION: (usize, [Window; 3]) = (
    0x9e1_dac0,
    [
        (0x6dd27, &[0x48, 0x8b, 0x05, 0x92, 0xfd, 0xda, 0x09]),
        (0x6dd33, &[0x48, 0x8b, 0x15, 0x8e, 0xfd, 0xda, 0x09]),
        (0x6dd48, &[0x48, 0x03, 0x15, 0x81, 0xfd, 0xda, 0x09]),
    ],
);

/// A place of the title whose buffers have a class the creation alone does
/// not say (`victory_gpu::port_classes::Class`, by its number: 1 card-only,
/// 3 dynamic, 4 read back), with the bytes compared as a [`Site`]'s are.
#[derive(Clone, Copy, Debug)]
pub struct ClassSite {
    pub returns: usize,
    pub window: Window,
    /// The bits the usage word must have (0: not asked).
    pub usage: u16,
    pub class: u8,
    pub what: &'static str,
    pub evidence: &'static str,
}

/// What [`classes`] found.
#[derive(Clone, Debug, Default)]
pub struct Classes {
    /// Where the creation returns to in the constructor of loaded buffers,
    /// if that code is as expected.
    pub placed: Option<usize>,
    /// The image offset of the translation's three words, if the creation
    /// reads them where expected.
    pub translation: Option<usize>,
    /// The rows that are the image's: place, usage bits, class.
    pub rows: Vec<(usize, u16, u8)>,
}

/// [`classes`] over the image's bytes.
pub fn classes_in(image: &[u8], placed: &Placed, translation: &(usize, [Window; 3]), sites: &[ClassSite]) -> Classes {
    let ends = placed.window.0.checked_add(placed.window.1.len());
    let placed_same = ends == Some(placed.returns) && window_in(image, placed.window) == Checked::Same;
    // Each of the three instructions names the word it is expected to: the
    // displacement is from the instruction's end.
    let named = |i: usize, (at, bytes): Window| {
        let Some(rel) = bytes.get(3..7).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(i32::from_le_bytes) else {
            return false;
        };
        (at + bytes.len()).checked_add_signed(rel as isize) == Some(translation.0 + 8 * i) && window_in(image, (at, bytes)) == Checked::Same
    };
    let translated = translation.1.iter().enumerate().all(|(i, &w)| named(i, w)) && translation.0 + 24 <= image.len();
    let rows = sites
        .iter()
        .filter(|s| s.window.0.checked_add(s.window.1.len()) == Some(s.returns) && window_in(image, s.window) == Checked::Same)
        .map(|s| (s.returns, s.usage, s.class))
        .collect();
    Classes { placed: placed_same.then_some(placed.returns), translation: translated.then_some(translation.0), rows }
}

/// Compares what the buffer classes rest on with the image of `size` bytes
/// mapped at `base`, and says what became of each.
///
/// # Safety
/// The image is mapped at `base` for `size` bytes, readable.
pub unsafe fn classes(base: usize, size: usize) -> Classes {
    // SAFETY: the caller's mapped image.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let found = classes_in(image, &PLACED, &TRANSLATION, CLASS_SITES);
    match found.placed {
        Some(at) => tracing::info!(returns = format_args!("{at:#x}"), "buffer classes: the constructor of buffers that come in loaded resources is as expected (VICTORY_PORT_CLASSES)"),
        None => tracing::warn!("buffer classes: the constructor of buffers that come in loaded resources is not the code expected (another build?): no buffer is taken as loaded"),
    }
    if found.translation.is_none() {
        tracing::warn!("buffer classes: the creation does not read its translation words where expected (another build?): buffers are kept at the processor's addresses");
    }
    if found.rows.len() != CLASS_SITES.len() {
        tracing::warn!(same = found.rows.len(), of = CLASS_SITES.len(), "buffer classes: places of the table left out, the title's bytes there are not the ones expected");
    }
    found
}

/// The places of game_scarlett_master.exe 1.0.2.1 whose buffers have a class
/// the creation alone does not say. Filled from the census and the reading
/// in `re_notes/classes.md`.
pub const CLASS_SITES: &[ClassSite] = &[];

#[cfg(test)]
mod tests {
    use super::*;

    /// What the classes rest on is handed over only where the image holds
    /// the bytes expected: the loaded buffers' constructor, the three
    /// instructions that read the translation's words (each naming its
    /// word), and each row.
    #[test]
    fn what_the_classes_rest_on_is_checked() {
        // An image with the call at 0x100 (returning to 0x105) and the three reads of words at 0x800.
        let mut image = vec![0x90u8; 0x1000];
        image[0x100..0x105].copy_from_slice(&[0xe8, 0x5a, 0x00, 0x00, 0x00]);
        let read = |at: usize, op: [u8; 3], word: usize| {
            let rel = (word as i64 - (at as i64 + 7)) as i32;
            let mut bytes = op.to_vec();
            bytes.extend(rel.to_le_bytes());
            bytes
        };
        let reads = [read(0x200, [0x48, 0x8b, 0x05], 0x800), read(0x210, [0x48, 0x8b, 0x15], 0x808), read(0x220, [0x48, 0x03, 0x15], 0x810)];
        for (i, bytes) in reads.iter().enumerate() {
            image[0x200 + 0x10 * i..0x207 + 0x10 * i].copy_from_slice(bytes);
        }
        let leaked: Vec<&'static [u8]> = reads.iter().map(|b| &*Box::leak(b.clone().into_boxed_slice())).collect();
        let placed = Placed { returns: 0x105, window: (0x100, &[0xe8, 0x5a, 0x00, 0x00, 0x00]) };
        let translation = (0x800, [(0x200, leaked[0]), (0x210, leaked[1]), (0x220, leaked[2])]);
        let row = ClassSite { returns: 0x105, window: (0x100, &[0xe8, 0x5a, 0x00, 0x00, 0x00]), usage: 0x88, class: 1, what: "a test's", evidence: "none" };
        let other = ClassSite { returns: 0x305, window: (0x300, &[0xe8, 0x5a, 0x00, 0x00, 0x00]), ..row };
        let found = classes_in(&image, &placed, &translation, &[row, other]);
        assert_eq!((found.placed, found.translation), (Some(0x105), Some(0x800)));
        assert_eq!(found.rows, [(0x105, 0x88, 1)]);
        // Another build: the call differs, and one of the reads names another word.
        image[0x101] = 0x5b;
        image[0x213] ^= 1;
        let found = classes_in(&image, &placed, &translation, &[row]);
        assert_eq!((found.placed, found.translation, found.rows.len()), (None, None, 0));
        // A read that is the image's but names another word than the table says.
        image[0x213] ^= 1;
        assert_eq!(classes_in(&image, &placed, &(0x808, translation.1), &[]).translation, None);
        // The table's own: the window ends where the creation returns, with a call of the creation's thunk.
        let (at, bytes) = PLACED.window;
        assert_eq!(at + bytes.len(), PLACED.returns);
        assert_eq!(bytes[bytes.len() - 5], 0xe8);
        let rel = i32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap());
        assert_eq!((PLACED.returns as i64 + i64::from(rel)) as usize, 0x4ec54f0);
        for (i, (at, bytes)) in TRANSLATION.1.iter().enumerate() {
            let rel = i32::from_le_bytes(bytes[3..7].try_into().unwrap());
            assert_eq!((at + 7).wrapping_add_signed(rel as isize), TRANSLATION.0 + 8 * i);
        }
        for s in CLASS_SITES {
            assert_eq!(s.window.0 + s.window.1.len(), s.returns, "{:#x}", s.returns);
            assert!(matches!(s.class, 1 | 3 | 4) && !s.what.is_empty() && !s.evidence.is_empty(), "{:#x}", s.returns);
        }
    }

    fn site(returns: usize, window: usize, bytes: &'static [u8]) -> Site {
        Site { returns, window: (window, bytes), len: 0, usage: 0, kind: Kind::ShadersOnly, sure: true, what: "a test's", evidence: "none" }
    }

    const CALL: &[u8] = &[0xff, 0x90, 0x28, 0x04, 0x00, 0x00];

    /// An image of NOPs with `call qword ptr [rax+0x428]` at 0x100, returning
    /// to 0x106.
    fn image() -> Vec<u8> {
        let mut image = vec![0x90u8; 0x200];
        image[0x100..0x106].copy_from_slice(CALL);
        image
    }

    /// A row is used only if the image holds its bytes where it says; one
    /// byte off, a row past the image's end or one whose window does not end
    /// where it returns to is left out.
    #[test]
    fn a_site_whose_bytes_differ_is_refused() {
        let mut image = image();
        let rows = [
            site(0x106, 0x100, CALL),
            // The same bytes expected one byte further on: not there.
            site(0x107, 0x101, CALL),
            // Another build: one byte of the displacement differs.
            site(0x106, 0x100, &[0xff, 0x90, 0x30, 0x04, 0x00, 0x00]),
            // Past the end of the image.
            site(0x203, 0x1fd, CALL),
            // The window does not end at the return address.
            site(0x120, 0x100, CALL),
            site(0x100, 0x100, CALL),
            site(0x100, 0x100, &[]),
            site(usize::MAX, usize::MAX - 2, CALL),
        ];
        assert_eq!(
            check_in(&image, &rows),
            [Checked::Same, Checked::Differs, Checked::Differs, Checked::Outside, Checked::Outside, Checked::Outside, Checked::Outside, Checked::Outside]
        );
        let creator = Creator { returns: 0x106, windows: &[(0x80, &[0x90, 0x90]), (0x100, CALL)] };
        // SAFETY: the test's own bytes.
        let found = unsafe { check(image.as_ptr() as usize, image.len(), &creator, &rows) };
        assert_eq!(found.creator, Some(0x106));
        assert_eq!(found.sites.len(), 1);
        assert_eq!((found.sites[0].returns, found.sites[0].kind), (0x106, Kind::ShadersOnly));
        // The image changed under a row that was the same: refused now.
        image[0x103] ^= 1;
        assert_eq!(check_in(&image, &rows[..1]), [Checked::Differs]);
        // SAFETY: as above.
        let found = unsafe { check(image.as_ptr() as usize, image.len(), &creator, &rows) };
        assert!(found.sites.is_empty() && found.creator.is_none());
    }

    /// The title's buffer creation is as expected only if every window of it
    /// is, and its last window ends at the return address: else the layer is
    /// not told where the title's buffer object is.
    #[test]
    fn the_creator_is_refused_if_any_of_its_code_differs() {
        let image = image();
        let same = Creator { returns: 0x106, windows: &[(0x80, &[0x90, 0x90]), (0x100, CALL)] };
        assert_eq!(creator_in(&image, &same), Checked::Same);
        // One byte of an earlier window differs (another build's prologue).
        let other = Creator { returns: 0x106, windows: &[(0x80, &[0x90, 0x91]), (0x100, CALL)] };
        assert_eq!(creator_in(&image, &other), Checked::Differs);
        // The windows do not end with the call that returns there.
        let off = Creator { returns: 0x108, windows: &[(0x100, CALL)] };
        assert_eq!(creator_in(&image, &off), Checked::Outside);
        let past = Creator { returns: 0x106, windows: &[(0x1ff, &[0x90, 0x90]), (0x100, CALL)] };
        assert_eq!(creator_in(&image, &past), Checked::Outside);
        assert_eq!(creator_in(&image, &Creator { returns: 0x106, windows: &[] }), Checked::Outside);
    }

    /// Every row of the table is well formed: its window ends with a call of
    /// one of the title's buffer factories that returns to the row's address,
    /// it says what it makes and why, a row that is acted on names a usage
    /// word with "unordered access", and no two rows name the same place and
    /// length. The creator's last window ends with its call of the device.
    #[test]
    fn the_table_is_well_formed() {
        // The factories (image offsets): +0x6ebaa0, +0xad0ad0, +0xb69420, +0x2477fe0, and +0x131a270,
        // which makes a texture or a buffer from an object (the transient placer's call).
        // +0x1d47da0 hands its arguments on to +0x6ebaa0.
        const FACTORIES: [usize; 6] = [0x6ebaa0, 0xad0ad0, 0xb69420, 0x2477fe0, 0x131a270, 0x1d47da0];
        let all: Vec<&Site> = SITES.iter().chain(SITES_CLASSES).collect();
        for (i, s) in all.iter().enumerate() {
            let (at, bytes) = s.window;
            assert_eq!(at + bytes.len(), s.returns, "{:#x}", s.returns);
            // `call rel32`: E8 and the distance from the return address.
            assert!(bytes.len() >= 5 && bytes[bytes.len() - 5] == 0xe8, "{:#x}", s.returns);
            let rel = i32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap());
            let target = (s.returns as i64 + i64::from(rel)) as usize;
            assert!(FACTORIES.contains(&target), "{:#x} calls {target:#x}", s.returns);
            assert!(!s.what.is_empty() && !s.evidence.is_empty(), "{:#x}", s.returns);
            if s.kind == Kind::ShadersOnly {
                assert!(s.usage & 0x80 != 0, "{:#x}: shaders cannot write a buffer made without unordered access", s.returns);
            }
            assert!(all[..i].iter().all(|o| (o.returns, o.len) != (s.returns, s.len)), "{:#x} twice", s.returns);
            assert!(s.sure || !SITES_CLASSES.iter().any(|o| o.returns == s.returns), "{:#x}: a row of the classes is sure or not there", s.returns);
        }
        for (i, n) in NAMES.iter().enumerate() {
            assert!(!n.name.is_empty() && !n.what.is_empty() && !n.evidence.is_empty());
            assert!(NAMES[..i].iter().all(|o| o.name != n.name), "{} twice", n.name);
        }
        let (at, bytes) = *CREATOR.windows.last().unwrap();
        assert_eq!(at + bytes.len(), CREATOR.returns);
        assert_eq!(bytes[bytes.len() - 6..], [0xff, 0x90, 0x28, 0x04, 0x00, 0x00], "call qword ptr [rax+428h]");
        assert_eq!(creator_in(&[0u8; 16], &CREATOR), Checked::Outside);
    }
}
