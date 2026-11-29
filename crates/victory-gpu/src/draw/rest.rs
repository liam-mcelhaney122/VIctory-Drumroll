//! The bind of the tables `crate::tablesrest` takes (`VICTORY_TABLES_REST`):
//! tables given from outside bound as our device wrote them, sampler tables
//! bound at the title's offset, and the slots a shader picks by an index
//! checked against the fill's notes. A module of its own beside
//! `State::bind_filled` (A2's), which calls into it for the picked slots.

use victory_shader::{ResourceType, RootType};

use super::{Root, State, TableGroup, TablePlan, known_ready, readable, readable_noted, view_kind};
use crate::descriptor::host::HostHeap;
use crate::host::HostList;
use crate::tablesrest::{Count, Kind, Why, count};

/// What [`State::bind_rest`] did with a table.
pub(super) enum Rest {
    /// Not one of its tables: the caller goes on (A2's bind, the old path).
    Not,
    /// Bound with nothing made, read or hashed.
    Bound,
    /// Goes the old way (counted why).
    Fell,
}

impl State {
    /// The table `group` reads, if it is one of `crate::tablesrest`'s: a
    /// table of the sampler heap, or one given from outside. See [`Rest`].
    pub(super) fn bind_rest(&mut self, list: &HostList, plan: &TablePlan, group: &TableGroup, compute: bool) -> Rest {
        use crate::tablesrest::{OUTSIDE, SAMPLERS, in_outside, on};
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(group.slot)) else {
            return Rest::Not;
        };
        let Some(heap) = self.heap_of(table) else {
            return Rest::Not;
        };
        let began = crate::tablesfill::cycles();
        let (kind, got) = if heap.samplers() {
            if !on(SAMPLERS) {
                return Rest::Not;
            }
            count(Count::SamplerBinds, 1);
            crate::portline::add(crate::portline::Fig::RestSamplersSeen, 1);
            (Kind::Samplers, self.bind_samplers(group, compute, heap, table))
        } else if on(OUTSIDE) && in_outside(table) {
            count(Count::OutsideBinds, 1);
            crate::portline::add(crate::portline::Fig::RestOutsideSeen, 1);
            (Kind::Outside, self.bind_outside(list, plan, group, compute, heap, table))
        } else {
            return Rest::Not;
        };
        let rest = match got {
            Ok(()) => {
                crate::tablesrest::bound(kind);
                Rest::Bound
            }
            Err(why) => {
                crate::tablesrest::fell_back(kind, why);
                Rest::Fell
            }
        };
        count(Count::BindCycles, crate::tablesfill::cycles().wrapping_sub(began));
        rest
    }

    /// The slots (counted from the table's first) a shader picks of
    /// `group`'s table by an index it computes from a root constant, as the
    /// fresh path computes them, less those the shader also names; `step` is
    /// the descriptor's size.
    fn picked(&self, group: &TableGroup, compute: bool, step: u32) -> Vec<u32> {
        crate::portline::add(crate::portline::Fig::RestPickedSeen, 1);
        let mut slots: Vec<u32> = group
            .indexed
            .iter()
            .map(|index| {
                let constant = self.user_value(compute, index.constant_slot, RootType::Constants, index.constant_dword);
                crate::tablesrest::picked_slot(index.byte_offset, constant, index.shift, step)
            })
            .filter(|&k| group.entry(k).is_none())
            .collect();
        slots.sort_unstable();
        slots.dedup();
        slots
    }

    /// For `State::bind_filled` (A2's ring tables): the slots `group`'s shader
    /// picks by an index; `Err`: the bind that computes them is off.
    pub(super) fn filled_picks(&self, group: &TableGroup, compute: bool) -> Result<Vec<u32>, crate::tablesfill::Why> {
        if group.indexed.is_empty() {
            return Ok(Vec::new());
        }
        if !crate::tablesrest::on(crate::tablesrest::PICKED) {
            return Err(crate::tablesfill::Why::Indexed);
        }
        Ok(self.picked(group, compute, 32))
    }

    /// For `State::bind_filled`: every slot picked by an index lies in the
    /// heap and was written by the table's own fill (`note` its first slot's).
    pub(super) fn picks_filled(notes: &crate::tablesfill::Notes, host: &HostHeap, first: u32, note: u32, picked: &[u32]) -> Result<(), crate::tablesfill::Why> {
        let serial = crate::tablesfill::note_parts(note).0;
        let mut slots = Vec::with_capacity(picked.len());
        for &k in picked {
            let at = first.checked_add(k).filter(|&at| at < host.count() && at < notes.count()).ok_or(crate::tablesfill::Why::Indexed)?;
            slots.push(notes.slot(at));
        }
        crate::tablesrest::picked_rule(serial, slots).map_err(|_| crate::tablesfill::Why::Indexed)
    }

    /// For `State::bind_filled`: the slots picked by an index made ready as
    /// the slots the shader names are, after the table was bound.
    pub(super) fn picks_ready(&mut self, list: &HostList, host: &HostHeap, first: u32, picked: &[u32]) {
        if picked.is_empty() {
            return;
        }
        for &k in picked {
            let _ = self.ready_shown(list, host, first + k, None);
        }
        crate::tablesrest::picked_bound(picked.len() as u64);
    }

    /// What the draw reads of slot `at` made ready from the view the slot
    /// shows as made (as `State::bind_filled` does), as `kind` or, for a slot
    /// the shader does not name, as its view's kind.
    fn ready_shown(&mut self, list: &HostList, host: &HostHeap, at: u32, kind: Option<ResourceType>) -> Result<(), Why> {
        let (view, words) = host.shown_view(at).ok_or(Why::Changed)?;
        let Some(kind) = kind.or_else(|| view_kind(&view)) else {
            return Ok(());
        };
        count(Count::EntriesReadied, 1);
        if crate::listcost::on() {
            if known_ready(&self.known, list, kind, words, || Some(view.clone())).is_none() {
                readable_noted(&mut self.known, list, kind, words, &view);
            }
        } else {
            readable(list, kind, &view);
        }
        if crate::descriptor::host::is_texture_view(&view) {
            host.texture_slot_tabled(at, true);
        } else {
            host.slot_tabled(at);
        }
        Ok(())
    }

    /// The check of a table bound so: each slot read, its record as the
    /// title's table has it now against what the host slot shows as made.
    fn check_shown(host: &HostHeap, table: u64, first: u32, step: u64, slots: impl IntoIterator<Item = u32>) {
        count(Count::CheckedBinds, 1);
        for k in slots {
            let words = crate::ownbuf::record_words(table + u64::from(k) * step);
            let key = if words[0] == crate::descriptor::VIEW_TAG { u64::from(words[2]) << 32 | u64::from(words[1]) } else { 0 };
            let shown = host.shown_key(first + k);
            if key != shown {
                count(Count::CheckRecords, 1);
                crate::tablesfill::fill_once!(slot = first + k, ?words, shown, "VICTORY_TABLES_REST_CHECK: a slot bound as written shows another record than the title's table");
            }
        }
    }

    /// A table of the title's sampler heap: bound at the title's offset (the
    /// caller's default), nothing made, read or hashed. The host's sampler
    /// heap mirrors the title's slot for slot and our device makes a
    /// sampler's host descriptor where the title writes its slot
    /// (`HostHeap::mirror`: samplers are never left for a draw).
    fn bind_samplers(&mut self, group: &TableGroup, compute: bool, heap: &crate::descriptor::Heap, table: u64) -> Result<(), Why> {
        if crate::rootlayout::on() {
            return Err(Why::Layout);
        }
        let host = heap.host().ok_or(Why::Heap)?;
        // (Every title slot one of the host's: the title's 128 in a host heap
        // of 2,048 with its null sampler last.)
        if host.count() < heap.slots() || (table - heap.start) % 16 != 0 {
            return Err(Why::Heap);
        }
        let first = heap.index(table).ok_or(Why::Heap)?;
        if group.entries.iter().any(|u| u.kind != ResourceType::Sampler) {
            return Err(Why::Kind);
        }
        let n = group.max_dword / 4 + 1;
        if first + n > heap.slots() {
            return Err(Why::Heap);
        }
        let picked = if group.indexed.is_empty() {
            Vec::new()
        } else if crate::tablesrest::on(crate::tablesrest::PICKED) {
            self.picked(group, compute, 16)
        } else {
            return Err(Why::Picked);
        };
        if picked.iter().any(|&k| first.checked_add(k).is_none_or(|at| at >= heap.slots())) {
            return Err(Why::Picked);
        }
        if crate::tablesrest::check_now(crate::tablesrest::Turn::Bind) {
            let named = group.entries.iter().map(|u| u.table_offset_dwords / 4);
            Self::check_shown(host, table, first, 16, named.chain(picked.iter().copied()));
        }
        if !picked.is_empty() {
            crate::tablesrest::picked_bound(picked.len() as u64);
        }
        Ok(())
    }

    /// A table given from outside: bound at the title's offset when every
    /// slot the draw reads was written by our device where the title copied
    /// into it, from a view's place, and nothing it names moved since; what
    /// it reads made ready as A2's bind does.
    fn bind_outside(&mut self, list: &HostList, plan: &TablePlan, group: &TableGroup, compute: bool, heap: &crate::descriptor::Heap, table: u64) -> Result<(), Why> {
        if !plan.rooted || group.has_cbv {
            return Err(Why::Constants);
        }
        let notes = crate::tablesfill::notes().ok_or(Why::Heap)?;
        if heap.start != notes.start || (table - heap.start) % 32 != 0 {
            return Err(Why::Heap);
        }
        let host = heap.host().ok_or(Why::Heap)?;
        let first = heap.index(table).ok_or(Why::Heap)?;
        let (_, end) = crate::tablesrest::span().ok_or(Why::Heap)?;
        let picked = if group.indexed.is_empty() {
            Vec::new()
        } else if crate::tablesrest::on(crate::tablesrest::PICKED) {
            self.picked(group, compute, 32)
        } else {
            return Err(Why::Picked);
        };
        let reach = |k: u32| first.checked_add(k).is_some_and(|at| at < host.count() && at < notes.count() && table + u64::from(k) * 32 < end);
        if !reach(group.max_dword / 8) {
            return Err(Why::Heap);
        }
        if !picked.iter().all(|&k| reach(k)) {
            return Err(Why::Picked);
        }
        let read = || group.entries.iter().filter(|u| u.kind != ResourceType::Cbv).map(|u| u.table_offset_dwords / 8).chain(picked.iter().copied());
        // (Moved since the write: with `crate::tablemoves` asked, judged after
        // the notes' rule, by the global sum of any slot read or per copy of
        // the slots read; without it, as before, slot by slot.)
        if crate::tablemoves::wanted() {
            let mut global = false;
            crate::tablesrest::outside_rule(read().map(|k| {
                let (note, moved) = notes.outside(first + k);
                global |= moved;
                (note, false)
            }))?;
            if crate::tablemoves::moved(host, global, read().map(|k| first + k)) {
                return Err(Why::Moved);
            }
            crate::tablemoves::taken(host, read().map(|k| first + k));
        } else {
            crate::tablesrest::outside_rule(read().map(|k| notes.outside(first + k)))?;
        }
        if crate::tablesrest::check_now(crate::tablesrest::Turn::Bind) {
            Self::check_shown(host, table, first, 32, read());
        }
        for u in group.entries.iter().filter(|u| u.kind != ResourceType::Cbv) {
            self.ready_shown(list, host, first + u.table_offset_dwords / 8, Some(u.kind))?;
        }
        for &k in &picked {
            self.ready_shown(list, host, first + k, None)?;
        }
        if !picked.is_empty() {
            crate::tablesrest::picked_bound(picked.len() as u64);
        }
        // (For `VICTORY_OUTSIDE_REUSE=check`: the slots this list reads, up to
        // the farthest, with their write counts now.)
        let reach = read().max().map_or(0, |k| k + 1);
        if let Some(sum) = crate::tablemoves::outside_bound(first, reach) {
            list.outside_read(first, reach, sum);
        }
        Ok(())
    }
}
