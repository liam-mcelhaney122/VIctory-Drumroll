use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

#[cfg(any(windows, test))]
const SKIP_CPU_CHECK_ENV: &str = "VICTORY_SKIP_CPU_CHECK";

#[cfg(any(windows, test))]
fn skip_cpu_check(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(any(windows, test))]
fn check_cpu_features_with(has_avx2: bool, skip_env: Option<&str>) -> Result<()> {
    if has_avx2 || skip_cpu_check(skip_env) {
        return Ok(());
    }
    anyhow::bail!(
        "this CPU does not support AVX2, which Xbox Series titles require; \
         set {SKIP_CPU_CHECK_ENV}=1 to bypass this check (for example under CPU emulation such as Intel SDE)"
    );
}

/// Pre-flight check before executing title code: Xbox Series binaries are
/// compiled for Zen 2 and require AVX2.
#[cfg(windows)]
fn check_cpu_features() -> Result<()> {
    #[cfg(target_arch = "x86_64")]
    let has_avx2 = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let has_avx2 = true;
    let skip = std::env::var(SKIP_CPU_CHECK_ENV).ok();
    check_cpu_features_with(has_avx2, skip.as_deref())
}

#[cfg(windows)]
pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Console,
) -> Result<()> {
    use std::sync::Arc;
    use victory_hle::{HleResolver, HostPolicy};
    use victory_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    if execute {
        check_cpu_features()?;
    }
    // A title that relaunched itself: the old process must be gone first.
    victory_hle::modules::lifecycle::wait_for_previous();
    let cfg = victory_core::Config::load()?;
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = victory_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    match victory_game::identify(&hash) {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }

    let images = cfg.cache_subdir("images")?;
    victory_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // The card UA buffers' maker table (VICTORY_CARD_UA, its census).
    #[cfg(windows)]
    if victory_hle::cardua::wanted() {
        victory_hle::cardua::use_folder(cfg.cache_subdir("card-ua")?);
    }
    let image = victory_loader::load(&prepared, &images)?;
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: run 65's memory map).
    let image_name = prepared.file_name();
    drop(prepared);
    drop(original);
    victory_hle::runtime::set_main_image(image.base());
    victory_hle::runtime::set_image_path(image.base(), exe);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    // A missing manifest leaves id 0 and no storage quota.
    let manifest =
        std::fs::read_to_string(title_dir.join("MicrosoftGame.config")).unwrap_or_default();
    let title = victory_hle::runtime::Title::from_manifest(&manifest);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    victory_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{:08X}/temp", title.id))?;
    victory_hle::modules::files::mount_at('T', &temp);
    victory_hle::runtime::set_title(victory_hle::runtime::Title { storage, ..title });
    victory_hle::console::set(match console {
        Console::SeriesX => victory_hle::console::Console::SeriesX,
        Console::SeriesS => victory_hle::console::Console::SeriesS,
    });
    println!("console        {}", victory_hle::console::current().name());
    let dlls = victory_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        victory_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }
    let imported: Vec<&str> = image
        .info()
        .imports
        .iter()
        .map(|m| m.dll.as_str())
        .collect();
    let mapped: Vec<&str> = dlls.iter().map(|(name, _)| name.as_str()).collect();
    let absent = absent_title_dlls(&imported, &mapped, &wanted);
    if !absent.is_empty() {
        let message = format!(
            "{} not in {}, and neither the host nor VIctory provides {}: the package is \
             incomplete; copy every file of the package next to the executable",
            absent.join(", "),
            title_dir.display(),
            if absent.len() == 1 { "it" } else { "them" },
        );
        println!("missing dlls   {message}");
        // None of their imports can be bound, so the title stops at its first
        // call into one (Grand Theft Auto VI 1.0.2.1 at +0x2237178 during
        // System Init, #930) with nothing saying why. Stubs only if asked for.
        if execute && matches!(unimplemented, Unimplemented::Trap) {
            anyhow::bail!(
                "the title's own DLLs are missing: {message} (`--unimplemented zero` runs it anyway)"
            );
        }
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if execute {
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, and nothing of it has run yet.
        unsafe { victory_loader::write_sites::apply_asked(&image_name, image.base(), size) };
    }
    // The layer names the title's callers by their offset in its image.
    #[cfg(windows)]
    if execute {
        victory_hle::title_image(image.base(), image.info().size_of_image as usize);
        // Its thread-local block, for what the layer reads of it
        // (`VICTORY_HOST_LISTS` by pass).
        if let Some(index) = victory_loader::title_tls_index() {
            victory_hle::title_tls(index);
        }
    }
    // The buffer port (VICTORY_PORT_BUFFERS): the places of the title's code
    // that make buffers of a known kind, those whose bytes are this image's.
    #[cfg(windows)]
    if execute && victory_hle::port_buffers::on() {
        use victory_hle::port_buffers::{Kind, Named, Rule, adopt, likely_too};
        use victory_loader::buffer_sites::{CREATOR, NAMES, SITES, check};
        // The rows read for the buffer classes only with their switch (VICTORY_PORT_CLASSES=1).
        let mut table = SITES.to_vec();
        if victory_hle::port_classes::rows() {
            table.extend_from_slice(victory_loader::buffer_sites::SITES_CLASSES);
        }
        // SAFETY: the image is mapped and stays so.
        let found = unsafe { check(image.base(), image.info().size_of_image as usize, &CREATOR, &table) };
        // The rows that are likely but not sure only if asked for.
        let used: Vec<_> = found.sites.iter().filter(|s| s.sure || likely_too()).collect();
        println!(
            "buffer port: {} of {} places of the title that make buffers are as expected ({} used); its buffer creation {}",
            found.sites.len(),
            table.len(),
            used.len(),
            if found.creator.is_some() { "is too" } else { "is not" }
        );
        let rules = used.iter().map(|s| Rule { returns: s.returns, len: s.len, usage: s.usage, kind: Kind::of(s.kind as u8) }).collect();
        let names = NAMES.iter().map(|n| Named { name: n.name, kind: Kind::of(n.kind as u8) }).collect();
        adopt(found.creator, rules, names);
    }
    // Renderer port #2 (VICTORY_PORT_DESCRIPTORS=1): the title's stores of
    // descriptor records tell the layer their slots.
    #[cfg(windows)]
    if execute && victory_hle::port_descriptors::on() {
        use victory_loader::descriptor_sites::{Hooked, SITES, apply_with};
        let size = image.info().size_of_image as usize;
        // (With the title's graphics reservation on card memory the stores
        // put their records into a side store too, `port_descriptors`.)
        let side = victory_hle::port_descriptors::side_wanted();
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // marks are a static (with the side store's cell).
        let done = unsafe { apply_with(image.base(), size, victory_hle::port_descriptors::marks_address(), &SITES, side) };
        let patched = done.iter().filter(|d| **d == Hooked::Done).count();
        println!(
            "renderer port 2: {patched} of {} descriptor record stores of the title patched{}",
            SITES.len(),
            if side { ", each putting its record into the side store too" } else { "" }
        );
        victory_hle::port_descriptors::hooked(image.base(), size, patched);
    }
    // Tables written at the title's fill (VICTORY_TABLES_AT_FILL=1): the
    // title's frame allocator pool made smaller, so that its view heap is the
    // host's slot for slot. (The fill's hooks are the table fill's, below.)
    #[cfg(windows)]
    if execute && victory_hle::tablesfill::wanted() {
        let size = image.info().size_of_image as usize;
        let most = victory_hle::tablesfill::pool_most();
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // stub's notes are a static of the layer's.
        let done = unsafe { victory_loader::pool_blocks::apply(image.base(), size, most, victory_hle::tablesfill::pool_seen_address()) }
            == victory_loader::pool_blocks::Hooked::Done;
        println!(
            "tables at fill: the title's frame allocator pool {}",
            if done { format!("at most {most} blocks of 128 KiB") } else { "left as the title sets it, tables go the old way".to_owned() }
        );
        victory_hle::tablesfill::pool_patched(image.base(), done);
    }
    // The table fill (VICTORY_TABLE_FILL): the title's calls of its
    // descriptor table filler tell the layer what they filled.
    #[cfg(windows)]
    if execute && victory_hle::tablefill::wanted() {
        use victory_loader::table_fill::{Hooked, SITES, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hook is the layer's.
        let patched = SITES
            .iter()
            .filter(|site| unsafe { apply(image.base(), size, victory_hle::tablefill::hook(), site) } == Hooked::Done)
            .count();
        println!("table fill: {patched} of {} calls of the title's table filler patched", SITES.len());
        victory_hle::tablefill::hooked(image.base(), patched, SITES.len());
        // The second filler's calls (VICTORY_BIND_HOLDERS: runs of the tables
        // given from outside): all or none.
        if victory_hle::tablefill::outside_wanted() {
            // SAFETY: as above.
            let all = unsafe { victory_loader::table_fill::apply_all(image.base(), size, victory_hle::tablefill::hook(), &victory_loader::table_fill::OUTSIDE_SITES) };
            println!("table fill: the second filler's calls {}", if all { "patched" } else { "left alone" });
            victory_hle::tablefill::outside_hooked(all);
        }
    }
    // The title's fence wait (VICTORY_FENCE_WAIT): its Sleep(0) poll calls
    // the layer, which waits until the fence moves when switched on.
    #[cfg(windows)]
    if execute && victory_hle::fencewait::wanted() {
        use victory_loader::fence_wait::{Hooked, PREDICATE, SLEEP_IAT, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hook is the layer's.
        let done = unsafe { apply(image.base(), size, victory_hle::fencewait::hook()) } == Hooked::Done;
        println!("fence wait: the title's Sleep(0) poll {}", if done { "patched" } else { "not patched" });
        victory_hle::fencewait::hooked(done, image.base() + PREDICATE, image.base() + SLEEP_IAT);
    }
    // The draw census (VICTORY_DRAW_CENSUS=1, diagnostics): counts only.
    #[cfg(windows)]
    if execute && victory_hle::drawcensus::wanted() {
        let size = image.info().size_of_image as usize;
        let [entry, pass_begin, pass_end, entity_begin, entity_end] = victory_hle::drawcensus::hooks();
        let hooks = victory_loader::draw_census::Hooks { entry, pass_begin, pass_end, entity_begin, entity_end };
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks are the layer's.
        let done = unsafe { victory_loader::draw_census::apply(image.base(), size, hooks) };
        println!("draw census: {}", if done.done { "every site patched".to_string() } else { format!("not patched ({})", done.why.unwrap_or("?")) });
        victory_hle::drawcensus::hooked(image.base(), size, done.done);
    }
    // The renderer port for writes (VICTORY_PORT_WRITES=1): the title's copy
    // of its table into its locked buffer copies only the pages that differ.
    #[cfg(windows)]
    if execute && victory_hle::port_writes::copy_wanted() {
        use victory_loader::port_writes::{COPY, Hooked, apply_copy};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // function is the layer's.
        let done = unsafe { apply_copy(image.base(), size, victory_hle::port_writes::copier_address(), &COPY) };
        println!("renderer port for writes: the title's copy of its table {}", if done == Hooked::Done { "patched" } else { "not patched" });
        victory_hle::port_writes::copy_hooked(done == Hooked::Done);
    }
    // Its other part (VICTORY_PORT_WRITES_FLAGS=1): the title's flag stores
    // look first, and write only what changes.
    #[cfg(windows)]
    if execute && victory_hle::port_writes::wanted() {
        use victory_loader::port_writes::{Hooked, SITES, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // cell is a static.
        let done = unsafe { apply(image.base(), size, victory_hle::port_writes::cell_address(), victory_hle::port_writes::counts_address(), &SITES) };
        let patched = done.iter().filter(|d| **d == Hooked::Done).count();
        println!("renderer port for writes: {patched} of {} flag stores of the title patched", SITES.len());
        victory_hle::port_writes::hooked(patched);
    }
    // The buffer classes (VICTORY_PORT_CLASSES): the title's buffer creation
    // and destructor tell the layer of every buffer object.
    // (The owned resources hear of buffers through them too.)
    #[cfg(windows)]
    if execute && (victory_hle::port_classes::wanted() || victory_hle::ownres::wanted() || victory_hle::cardua::wanted()) {
        use victory_hle::port_classes::{Class, Row, Told, adopt, gone_hook, hooked, made_hook, making_hook};
        use victory_loader::buffer_hook::{GONE, Hooked, MADE, MAKING, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image is mapped and stays so.
        let found = unsafe { victory_loader::buffer_sites::classes(image.base(), size) };
        let mut rows: Vec<Row> = found.rows.iter().map(|&(place, usage, class)| Row { place: place as u32, usage, class: Class::of(class) }).collect();
        // The card-only rows of the buffer port are rows here too (named
        // here, acted on there).
        {
            use victory_loader::buffer_sites::{CREATOR, Kind, SITES, SITES_CLASSES, check};
            let table: Vec<_> = SITES.iter().chain(SITES_CLASSES).copied().collect();
            // SAFETY: as above.
            let sites = unsafe { check(image.base(), size, &CREATOR, &table) };
            rows.extend(sites.sites.iter().filter(|s| s.kind == Kind::ShadersOnly).map(|s| Row { place: s.returns as u32, usage: s.usage, class: Class::CardOnly }));
        }
        adopt(Told { placed: found.placed.map(|p| p as u32), translation: found.translation, rows });
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks are the layer's.
        let (making, made, gone) = unsafe {
            (
                apply(image.base(), size, making_hook(), &MAKING) == Hooked::Done,
                apply(image.base(), size, made_hook(), &MADE) == Hooked::Done,
                apply(image.base(), size, gone_hook(), &GONE) == Hooked::Done,
            )
        };
        let said = |done: bool| if done { "patched" } else { "not patched" };
        println!("buffer classes: the title's buffer creation {} at its beginning and {} at its end, its buffer destructor {}", said(making), said(made), said(gone));
        hooked(making, made, gone);
    }
    // The title's constants tables over card memory of ours (VICTORY_CONSTANTS_TABLE): they hear
    // of the two creations through the creation's beginning, placed here where the classes above
    // did not place it (alone: the classes stay off). The block above places it for the classes,
    // the owned resources and the card's unordered-access buffers; the same three are left out
    // here, or the second placing would find its bytes changed and say "not patched".
    #[cfg(windows)]
    if execute
        && victory_hle::constants_table_wanted()
        && !(victory_hle::port_classes::wanted() || victory_hle::ownres::wanted() || victory_hle::cardua::wanted())
    {
        use victory_loader::buffer_hook::{Hooked, MAKING, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the hook is the layer's.
        let making = unsafe { apply(image.base(), size, victory_hle::port_classes::making_hook(), &MAKING) } == Hooked::Done;
        println!("constants table: the title's buffer creation {} at its beginning", if making { "patched" } else { "not patched: the tables stay in the title's memory" });
    }
    // The lock census (VICTORY_LOCK_CENSUS=1, diagnostics): the title's
    // buffer lock and unlock tell the layer first. The buffer classes want
    // the lock too: a buffer the title locks is one it writes.
    #[cfg(windows)]
    if execute && (victory_hle::port_locks::wanted() || victory_hle::port_classes::wanted() || victory_hle::ownres::wanted() || victory_hle::cardua::wanted()) {
        use victory_loader::port_locks::{Hooked, LOCK, UNLOCK, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks are the layer's.
        let (lock, unlock) = unsafe {
            (
                apply(image.base(), size, victory_hle::port_locks::lock_hook(), &LOCK) == Hooked::Done,
                apply(image.base(), size, victory_hle::port_locks::unlock_hook(), &UNLOCK) == Hooked::Done,
            )
        };
        println!("lock census: the title's lock {}, its unlock {}", if lock { "patched" } else { "not patched" }, if unlock { "patched" } else { "not patched" });
        victory_hle::port_locks::hooked(lock, unlock);
    }
    // The owned resources (VICTORY_OWN_RESOURCES=census or 1): the title's
    // texture creation and release, its loaded resources' chunks and their
    // write-back, and its streamed pages tell the layer; all of them or none.
    #[cfg(windows)]
    if execute && victory_hle::ownres::wanted() {
        use victory_loader::own_resources::{Hooks, TABLE, apply};
        let size = image.info().size_of_image as usize;
        let [texture_making, texture_made, texture_given, texture_gone, chunks, chunks_free, pages, video, done] = victory_hle::ownres::hook_addresses();
        let hooks = Hooks { texture_making, texture_made, texture_given, texture_gone, chunks, chunks_free, pages, video, done };
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks are the layer's.
        let applied = unsafe { apply(image.base(), size, &hooks, &TABLE) };
        match &applied {
            Ok(a) => println!("own resources: the title's resource places patched ({} calls of its write-back)", a.done_calls),
            Err(why) => println!("own resources: nothing patched: {why}"),
        }
        victory_hle::ownres::hooked(applied.is_ok(), victory_hle::ownres::TILED_HEAP);
        // R5's writers tell the layer at the write (VICTORY_OWN_RESOURCES_TOLD=1).
        if applied.is_ok() && victory_hle::ownres::told_wanted() {
            use victory_loader::own_resources::{SIZE_OF_IMAGE, STAMP, TOLD, apply_entries};
            // SAFETY: as above.
            let told = unsafe { apply_entries(image.base(), size, (STAMP, SIZE_OF_IMAGE), &TOLD, &victory_hle::ownres::told_hook_addresses()) };
            println!("own resources: R5's writers {}", if told.is_ok() { "patched" } else { "not patched" });
            victory_hle::ownres::told_hooked(told.is_ok());
        }
    }
    // Unordered-access buffers the title never reads back, in card memory of
    // ours (VICTORY_CARD_UA): its buffer memory's allocation and free go
    // through the layer; both or neither.
    #[cfg(windows)]
    if execute && victory_hle::cardua::patch_wanted() {
        let size = image.info().size_of_image as usize;
        let [allocating, freeing, cell] = victory_hle::cardua::hook_addresses();
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks and the cell are the layer's statics.
        let applied = unsafe { victory_loader::card_ua::apply(image.base(), size, allocating, freeing, cell) };
        match &applied {
            Ok(()) => println!("card UA buffers: the title's buffer memory allocation and free patched"),
            Err(why) => println!("card UA buffers: nothing patched: {why}"),
        }
        victory_hle::cardua::hooked(applied.is_ok());
    }
    // Processor-part pieces on pages of their own (VICTORY_PIECE_SPLIT=1):
    // the title's piece allocator asks the layer which page; all three
    // places or none.
    #[cfg(windows)]
    if execute && victory_hle::piecesplit::wanted() {
        let size = image.info().size_of_image as usize;
        let [kind, walk, new_page] = victory_hle::piecesplit::hook_addresses();
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks are the layer's.
        let applied = unsafe { victory_loader::piece_split::apply(image.base(), size, kind, walk, new_page) };
        match &applied {
            Ok(()) => println!("piece split: the title's piece allocator patched"),
            Err(why) => println!("piece split: nothing patched: {why}"),
        }
        victory_hle::piecesplit::hooked(applied.is_ok());
    }
    // The tiled heap's failure flag: its three stores counted (the piece split's line and the
    // owned resources' line), with either switch.
    #[cfg(windows)]
    if execute && (victory_hle::piecesplit::wanted() || victory_hle::ownres::wanted()) {
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet; the counts are the layer's static.
        let counted = unsafe { victory_loader::piece_split::apply_failures(image.base(), size, victory_hle::piecesplit::failure_counts_address()) };
        println!("tiled heap: {counted} of 3 stores of its failure flag counted");
    }
    // The title's allocator bookkeeping in the graphics buffer
    // (VICTORY_GFX_ALLOC=count, check or 1): its slab links, pool-block
    // nodes, fixed-pool links and slot-block moves go through the layer; all
    // of the rows or none.
    #[cfg(windows)]
    if execute && victory_hle::gfxalloc::wanted() {
        use victory_loader::gfx_alloc::{TABLE, apply};
        use victory_loader::own_resources::{SIZE_OF_IMAGE, STAMP};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hooks are the layer's.
        let applied = unsafe { apply(image.base(), size, &victory_hle::gfxalloc::hook_addresses(), &TABLE, STAMP, SIZE_OF_IMAGE) };
        match &applied {
            Ok(rows) => println!("gfx alloc: {rows} rows of the title's allocator bookkeeping patched"),
            Err(why) => println!("gfx alloc: nothing patched: {why}"),
        }
        victory_hle::gfxalloc::hooked(applied.is_ok());
    }
    // The allocator census (VICTORY_ALLOC_CENSUS=1, diagnostics): where the
    // title's pool of frame blocks is described. Nothing is patched.
    #[cfg(windows)]
    if execute && victory_hle::port_alloc::wanted() {
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped.
        match unsafe { victory_loader::alloc_sites::find(image.base(), size) } {
            Ok(g) => {
                let at = |offset: usize| image.base() + offset;
                println!("allocator census: the title's pool of frame blocks found where expected");
                victory_hle::port_alloc::found(victory_hle::port_alloc::Globals {
                    base: at(g.base),
                    records: at(g.records),
                    blocks: at(g.blocks),
                    block_bytes: at(g.block_bytes),
                    card_base: at(g.card_base),
                });
            }
            Err(what) => println!("allocator census: not read, the title's bytes differ at {what} (another build?)"),
        }
    }
    // The owned graphics buffer (VICTORY_OWN_BUFFER=1): the title's
    // give-backs and write-back tell the layer, and where its buffer lies is
    // read from its globals. Needs the pool's description just above.
    #[cfg(windows)]
    if execute && victory_hle::ownbuf::wanted() {
        use victory_loader::own_buffer::{GIVE_BACK, GIVE_BACK_2, Hooked, WRITE_BACK, apply, find};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped.
        match unsafe { find(image.base(), size) } {
            Ok(g) => {
                let at = |offset: usize| image.base() + offset;
                victory_hle::ownbuf::found(victory_hle::ownbuf::Globals {
                    pool_base: at(g.pool_base),
                    pool_size: at(g.pool_size),
                    p4_base: at(g.p4_base),
                    p4_size: at(g.p4_size),
                    p5_base: at(g.p5_base),
                    p5_size: at(g.p5_size),
                    slices: at(g.slices),
                    slice_bytes: at(g.slice_bytes),
                    slice_counts: at(g.slice_counts),
                    current: at(g.current),
                    packed: at(g.packed),
                    tail: at(g.tail),
                    tail_bytes: at(g.tail_bytes),
                    slab_count: at(g.slab_count),
                    slab_table: at(g.slab_table),
                    slab_2: at(g.slab_2),
                    heap_base: at(g.heap_base),
                    heap_bytes: at(g.heap_bytes),
                    heap_range: at(g.heap_range),
                    heap_range_bytes: at(g.heap_range_bytes),
                    heap_bitmap: at(g.heap_bitmap),
                });
                // SAFETY: the image stays mapped, nothing of it has run yet,
                // and the hooks are the layer's.
                let (give, give_2, back) = unsafe {
                    (
                        apply(image.base(), size, victory_hle::ownbuf::give_back_hook(), &GIVE_BACK) == Hooked::Done,
                        apply(image.base(), size, victory_hle::ownbuf::give_back_2_hook(), &GIVE_BACK_2) == Hooked::Done,
                        apply(image.base(), size, victory_hle::ownbuf::write_back_hook(), &WRITE_BACK) == Hooked::Done,
                    )
                };
                let said = |done: bool| if done { "patched" } else { "not patched" };
                println!("own buffer: the give-backs {} and {}, the write-back {}", said(give), said(give_2), said(back));
                victory_hle::ownbuf::hooked(give, give_2, back);
                // The material heap told by its four writers
                // (VICTORY_OWN_BUFFER_HEAP_HOOKS, off unless asked for).
                if victory_hle::ownbuf::heap_hooks_wanted() {
                    // SAFETY: as above.
                    let placed = victory_loader::own_buffer::HEAP_WRITERS
                        .iter()
                        .filter(|entry| unsafe { apply(image.base(), size, victory_hle::ownbuf::heap_writer_hook(), entry) } == Hooked::Done)
                        .count();
                    println!("own buffer: {placed} of the material heap's 4 writers patched");
                    victory_hle::ownbuf::heap_hooked(placed);
                }
            }
            Err(what) => println!("own buffer: not owned, the title's bytes differ at {what} (another build?)"),
        }
    }
    // The graphics reservation moved (VICTORY_OWN_BUFFER_REDIRECT): the
    // routine that makes it tells the layer its five sizes before it asks
    // for the memory. One place, compared before it is written; not patched,
    // nothing is moved.
    #[cfg(windows)]
    if execute && victory_hle::ownbuf::redirect_wanted() {
        use victory_loader::own_buffer::{Hooked, MAKE, apply};
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped, nothing of it has run yet, and the
        // hook is the layer's.
        let done = unsafe { apply(image.base(), size, victory_hle::ownbuf::making_hook(), &MAKE) } == Hooked::Done;
        println!("own buffer: the making of the graphics buffer {} (VICTORY_OWN_BUFFER_REDIRECT)", if done { "tells its sizes" } else { "is not patched: nothing is moved" });
        victory_hle::ownbuf::redirect_hooked(done);
        // The side store of the view heap's records forgets a pool block's
        // slots when the title takes the block
        // (VICTORY_OWN_BUFFER_REDIRECT_FORGET, on with the side store): both
        // takes or neither, every byte compared first.
        if done && victory_hle::port_descriptors::forget_wanted() {
            // SAFETY: as above.
            let placed = unsafe { victory_loader::own_buffer::apply_block_taken(image.base(), size, victory_hle::port_descriptors::block_taken_hook()) };
            println!("own buffer: the takes of a pool block {} (VICTORY_OWN_BUFFER_REDIRECT_FORGET)", if placed { "tell the side store" } else { "are not patched" });
            victory_hle::port_descriptors::forget_hooked(placed);
        }
        // The title's allocator routines that read bookkeeping in the buffer
        // count their calls (VICTORY_OWN_BUFFER_ALLOC_COUNT=1): each one on
        // its own, one that is not patched is not counted.
        if done && victory_hle::ownbuf::alloc_counts_wanted() {
            let hooks = victory_hle::ownbuf::alloc_reader_hooks();
            // SAFETY: as above.
            let placed = victory_loader::own_buffer::ALLOC_READERS.iter().zip(hooks).map(|(entry, hook)| unsafe { apply(image.base(), size, hook, entry) } == Hooked::Done).collect::<Vec<_>>();
            println!("own buffer: {} of the 5 allocator routines that read bookkeeping in the buffer count their calls", placed.iter().filter(|p| **p).count());
            victory_hle::ownbuf::alloc_readers_hooked(&placed);
        }
        // The title's record arrays answered with ordinary memory beside the
        // fifth part (VICTORY_OWN_BUFFER_TWIN, off unless asked for): the
        // three places that take one from an arena, all or none, every byte
        // compared first.
        if done && victory_hle::ownbuf::twin_wanted() {
            // SAFETY: as above.
            let placed = unsafe { victory_loader::own_buffer::apply_records_made(image.base(), size, victory_hle::ownbuf::twin_hooks()) };
            println!("own buffer: the record arrays' allocations {} (VICTORY_OWN_BUFFER_TWIN)", if placed { "are answered beside the fifth part" } else { "are not patched" });
            victory_hle::ownbuf::twin_hooked(placed);
        }
    }
    // The frame rate (VICTORY_FRAME_INTERVAL_MS, off without it): our frame
    // clock ticks at that interval (victory-gpu), and the title is given
    // the matching rate in place of its setting's 30 (VICTORY_TITLE_FPS
    // overrides it; `off` leaves the title alone).
    #[cfg(windows)]
    if execute && let Some(ms) = victory_loader::frame_rate::asked_interval_ms() {
        use victory_loader::frame_rate::{Patched, SITES, apply, title_interval_us, title_rate};
        let asked = std::env::var("VICTORY_TITLE_FPS").ok();
        match title_rate(ms, asked.as_deref()) {
            Some(rate) => {
                let size = image.info().size_of_image as usize;
                // SAFETY: the image stays mapped and nothing of it has run yet.
                let done = unsafe { apply(image.base(), size, rate, &SITES) };
                let patched = done.iter().filter(|d| **d == Patched::Done).count();
                println!(
                    "frame rate: our clock {ms} ms; the title's rate {rate} ({patched} of {} reads of its setting patched; it asks for {} us at 60 Hz)",
                    SITES.len(),
                    title_interval_us(rate, false)
                );
            }
            None => println!("frame rate: our clock {ms} ms; the title's own rate (30) left as it is"),
        }
    }
    // The output size and render scale (VICTORY_OUTPUT, VICTORY_RENDER_SCALE,
    // VICTORY_UPSCALER; each off without it).
    #[cfg(windows)]
    if execute {
        let size = image.info().size_of_image as usize;
        // SAFETY: the image stays mapped and nothing of it has run yet.
        unsafe { victory_loader::resolution::apply_asked(image.base(), size) };
    }
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    victory_loader::report_crashes();
    victory_loader::set_before_thread_shutdown(victory_hle::known_pipelines::flush);
    victory_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    victory_hle::runtime::use_console_timers();
    #[cfg(feature = "diagnostics")]
    diagnostics(&image, &cfg);
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    victory_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    // SAFETY: imports are bound; from here on we run title code.
    let main = unsafe { Arc::new(image).spawn_main(dlls)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    victory_hle::known_pipelines::flush();
    println!("title exited with {code}");
    Ok(())
}

/// The debugging aids (README): scheduled stack dumps, watched values and
/// memory saved on a crash.
#[cfg(all(windows, feature = "diagnostics"))]
fn diagnostics(image: &victory_loader::LoadedImage, cfg: &victory_core::Config) {
    victory_loader::dump_stacks_on_schedule();
    victory_loader::profile_on_schedule(victory_hle::frame_phase);
    victory_hle::modules::audio::capture::start();
    watch(image.base(), image.info().size_of_image as usize);
    timers(image.base(), image.info().size_of_image as usize);
    poke(image.base(), image.info().size_of_image as usize);
    // Debugging aid: `VICTORY_CRASH_SAVE=<rva>:<len>,...` (hex) writes those
    // title ranges to `crash-<rva>.bin` in the cache dir on a crash.
    let size = image.info().size_of_image as usize;
    let ranges = std::env::var("VICTORY_CRASH_SAVE").unwrap_or_default();
    let hex = |s: &str| usize::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    victory_loader::save_on_crash(
        ranges
            .split(',')
            .filter_map(|r| r.split_once(':'))
            .filter_map(|(rva, len)| Some((hex(rva)?, hex(len)?)))
            .filter(|&(rva, len)| rva.checked_add(len).is_some_and(|end| end <= size))
            .map(|(rva, len)| {
                let file = cfg.cache_dir.join(format!("crash-{rva:x}.bin"));
                (image.base() + rva, len, file)
            })
            .collect(),
    );
}

/// Debugging aid: `VICTORY_WATCH=<rva>,...` (hex) logs the u32 at each
/// title+rva whenever it changes, polled every 5 ms (an engine's state, say).
#[cfg(all(windows, feature = "diagnostics"))]
fn watch(base: usize, size: usize) {
    let Ok(list) = std::env::var("VICTORY_WATCH") else {
        return;
    };
    let rvas: Vec<usize> = list
        .split(',')
        .filter_map(|r| usize::from_str_radix(r.trim().trim_start_matches("0x"), 16).ok())
        .filter(|&rva| rva + 4 <= size)
        .collect();
    std::thread::spawn(move || {
        let mut seen = vec![None; rvas.len()];
        loop {
            for (&rva, seen) in rvas.iter().zip(&mut seen) {
                // SAFETY: four bytes inside the mapped image, checked above.
                let value = unsafe { ((base + rva) as *const u32).read_volatile() };
                if *seen != Some(value) {
                    eprintln!("VIctory: title+{rva:#x} = {value:#x}");
                    *seen = Some(value);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
}

/// Debugging aid: `VICTORY_TIMER_LOG=1` logs the title's timers once a
/// second (`victory_loader::frame_rate`): its frame time and limiter flag,
/// and each timer's two times, step in seconds and in milliseconds. Whether
/// game time keeps to the wall clock at any frame rate is read from these.
#[cfg(all(windows, feature = "diagnostics"))]
fn timers(base: usize, size: usize) {
    use victory_loader::frame_rate::{FRAME_US, LIMITER_ON, TIMERS};
    if std::env::var("VICTORY_TIMER_LOG").ok().as_deref() != Some("1") {
        return;
    }
    if TIMERS.iter().chain([&FRAME_US, &LIMITER_ON]).any(|&rva| rva + 0x14 > size) {
        return;
    }
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let u32_at = |rva: usize| {
            // SAFETY: inside the mapped image (checked above), title data.
            unsafe { ((base + rva) as *const u32).read_volatile() }
        };
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let timers: Vec<String> = TIMERS
                .iter()
                .map(|&t| {
                    let step = f32::from_bits(u32_at(t + 0xc));
                    format!("{} {} {step:.4} {}", u32_at(t), u32_at(t + 4), u32_at(t + 0x10))
                })
                .collect();
            eprintln!(
                "VIctory: the title's timers at {} ms: frame_us {} limiter {} frames {}; timers (time ms, frames, step s, step ms): {}",
                start.elapsed().as_millis(),
                u32_at(FRAME_US),
                u32_at(LIMITER_ON) & 0xff,
                victory_hle::frames_begun(),
                timers.join(" | ")
            );
        }
    });
}

/// Debugging aid: `VICTORY_POKE=<rva>:<byte>,...` (hex) writes the byte at
/// each title+rva twice a second. A title that ends itself when its main
/// loop has not ticked for a while (Grand Theft Auto VI: 30 s) runs on
/// through slower frames with its tick flag poked. The address must be
/// writable title data.
#[cfg(all(windows, feature = "diagnostics"))]
fn poke(base: usize, size: usize) {
    let Ok(list) = std::env::var("VICTORY_POKE") else {
        return;
    };
    let hex = |s: &str| usize::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    let pokes: Vec<(usize, u8)> = list
        .split(',')
        .filter_map(|p| p.split_once(':'))
        .filter_map(|(rva, byte)| Some((hex(rva)?, u8::try_from(hex(byte)?).ok()?)))
        .filter(|&(rva, _)| rva < size)
        .collect();
    std::thread::spawn(move || {
        loop {
            for &(rva, byte) in &pokes {
                // SAFETY: a byte inside the mapped image, checked above.
                unsafe { ((base + rva) as *mut u8).write_volatile(byte) };
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

/// DLLs the host or our runtime provide are never taken from the title.
#[cfg(windows)]
fn title_dll(host: &victory_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !victory_hle::registry().iter().any(|m| m.serves(dll))
}

/// The DLLs among `imported` (the main image's static imports) that must
/// come from the title's folder (`wanted`) but were not mapped from it:
/// none of their imports can be bound. Each named once, case ignored.
#[cfg(any(windows, test))]
fn absent_title_dlls(
    imported: &[&str],
    mapped: &[&str],
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut absent: Vec<String> = Vec::new();
    for &dll in imported {
        let known = |list: &[&str]| list.iter().any(|m| m.eq_ignore_ascii_case(dll));
        if wanted(dll) && !known(mapped) && !absent.iter().any(|a| a.eq_ignore_ascii_case(dll)) {
            absent.push(dll.to_owned());
        }
    }
    absent
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
#[cfg(windows)]
struct LateDlls {
    host: victory_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: victory_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, victory_loader::LoadedImage)>>,
    lock: LoaderLock,
}

#[cfg(windows)]
impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, victory_loader::BindReport),
    ) -> Result<Option<usize>> {
        use victory_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new = victory_loader::load_title_dll(
                    file,
                    &self.title_dir,
                    &self.cache_dir,
                    &wanted,
                )?;
                let hle = victory_hle::HleResolver::new(self.host.clone());
                let old = victory_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = victory_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[cfg(windows)]
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

#[cfg(windows)]
impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let lock = || self.owner.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut owner = lock();
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        let result = f();
        let mut owner = lock();
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = None;
            self.free.notify_one();
        }
        result
    }
}

#[cfg(test)]
mod absent_tests {
    use super::absent_title_dlls;

    #[test]
    fn title_dlls_missing_from_the_folder_are_named_once() {
        // The host provides kernel32, our runtime d3d12_xs; the rest are the
        // title's own (#930: the four DLLs beside the executable missing).
        let wanted = |dll: &str| {
            !["KERNEL32.dll", "d3d12_xs.dll"]
                .iter()
                .any(|h| h.eq_ignore_ascii_case(dll))
        };
        let imported = [
            "KERNEL32.dll",
            "d3d12_xs.dll",
            "XboxBvhBuilder.dll",
            "MSVCP140.dll",
            "Bink2Scarlett.dll",
            "xboxbvhbuilder.dll",
        ];
        let mapped = ["msvcp140.dll"];
        assert_eq!(
            absent_title_dlls(&imported, &mapped, &wanted),
            ["XboxBvhBuilder.dll", "Bink2Scarlett.dll"]
        );
    }

    #[test]
    fn a_complete_package_has_nothing_absent() {
        let wanted = |dll: &str| dll.starts_with("Title");
        assert!(absent_title_dlls(&["Title.dll", "Host.dll"], &["TITLE.DLL"], &wanted).is_empty());
        assert!(absent_title_dlls(&[], &[], &wanted).is_empty());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::{Arc, Mutex};

    #[test]
    fn loader_lock_is_reentrant_and_exclusive() {
        let lock = Arc::new(super::LoaderLock::default());
        assert_eq!(lock.hold(|| lock.hold(|| 7)), 7);
        let order = Arc::new(Mutex::new(Vec::new()));
        let other = lock.hold(|| {
            let (theirs, their_order) = (lock.clone(), order.clone());
            let other = std::thread::spawn(move || {
                theirs.hold(|| their_order.lock().unwrap().push(2));
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            order.lock().unwrap().push(1);
            other
        });
        other.join().unwrap();
        assert_eq!(*order.lock().unwrap(), [1, 2]);
    }

    #[test]
    fn cpu_feature_check_matches_host() {
        let skip = std::env::var(super::SKIP_CPU_CHECK_ENV).ok();
        #[cfg(target_arch = "x86_64")]
        let expected_ok =
            std::arch::is_x86_feature_detected!("avx2") || skip.as_deref() == Some("1");
        #[cfg(not(target_arch = "x86_64"))]
        let expected_ok = true;
        assert_eq!(super::check_cpu_features().is_ok(), expected_ok);
    }
}

#[cfg(test)]
mod cpu_check_tests {
    use super::{SKIP_CPU_CHECK_ENV, check_cpu_features_with};

    #[test]
    fn avx2_present_passes() {
        assert!(check_cpu_features_with(true, None).is_ok());
        assert!(check_cpu_features_with(true, Some("0")).is_ok());
        assert!(check_cpu_features_with(true, Some("1")).is_ok());
    }

    #[test]
    fn avx2_missing_fails_with_clear_error() {
        for skip in [None, Some(""), Some("0"), Some("true")] {
            let err = check_cpu_features_with(false, skip).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("AVX2"), "unexpected error: {msg}");
            assert!(msg.contains("Xbox Series"), "unexpected error: {msg}");
            assert!(msg.contains(SKIP_CPU_CHECK_ENV), "unexpected error: {msg}");
        }
    }

    #[test]
    fn skip_env_var_bypasses_missing_avx2() {
        assert!(check_cpu_features_with(false, Some("1")).is_ok());
    }
}

#[cfg(not(windows))]
pub fn run(_: &Path, _: Unimplemented, _: bool, _: bool, _: Console) -> Result<()> {
    anyhow::bail!("running titles requires Windows")
}
