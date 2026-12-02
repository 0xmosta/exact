//! Native button measurement before publication. LLP 1069.011.001 D11; LLP 1208.000 D1.
#[path = "buttons_index.rs"]
mod index;

use super::*;
use crate::{ButtonMeasure, ButtonMeasureRequest, PropId};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub(super) enum ButtonCheck {
    Retry = 0,
    Compare = 1,
    Refresh = 2,
}

type Checks = IdMap<NodeId, u32>;
const UNMEASURED: u32 = u32::MAX;
const SCRATCH_RELEASE_CAP: usize = 64;

#[derive(Clone, Default)]
pub(super) struct ButtonWork {
    controls: IdMap<NodeId, u32>,
    pending: Checks,
    index: index::Index,
    pub(super) dirty: IdSet<NodeId>,
    // A hidden ancestor or another root owns pending checks until it wakes.
    parked: Checks,
    groups: Vec<(NodeId, Checks)>,
    parked_on: IdMap<NodeId, NodeId>,
    global_context: Option<GlobalContext>,
    root_viewports: IdMap<NodeId, (u32, u32)>,
    records: Vec<(NodeId, ButtonRecord)>,
    widths_changed: IdSet<NodeId>,
    widths_removed: Vec<u32>,
}

impl ButtonWork {
    fn is_idle_empty(&self) -> bool {
        self.controls.is_empty() && self.widths_removed.is_empty()
    }

    fn remove(&mut self, node: NodeId, slot: u32) {
        if !self.root_viewports.is_empty() {
            self.root_viewports.remove(&node);
        }
        if let Some(index) = self.controls.remove(&node) {
            self.index.remove(node, slot);
            if !self.parked_on.is_empty() {
                self.unpark(node);
            }
            if !self.pending.is_empty() {
                self.pending.remove(&node);
            }
            if !self.widths_changed.is_empty() {
                self.widths_changed.remove(&node);
            }
            if index != UNMEASURED {
                self.records.swap_remove(index as usize);
                if let Some((moved, _)) = self.records.get(index as usize) {
                    *self
                        .controls
                        .get_mut(moved)
                        .expect("button record has an index") = index;
                }
            }
            if self.controls.is_empty() {
                self.controls = IdMap::default();
                self.records = Vec::new();
            } else {
                if self.controls.capacity() > 2 * self.controls.len().max(16) {
                    self.controls.shrink_to_fit();
                }
                if self.records.capacity() > 2 * self.records.len().max(16) {
                    self.records.shrink_to_fit();
                }
            }
        }
        if !self.dirty.is_empty() {
            self.dirty.remove(&node);
        }
        if !self.parked.is_empty() {
            self.wake(node);
        }
    }

    #[cold]
    #[inline(never)]
    fn register(&mut self, arena: &NodeArena, slot: u32, node: NodeId) {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.controls.entry(node) {
            entry.insert(UNMEASURED);
            let mut moved = Vec::new();
            self.index.insert(node, arena, slot, &mut moved);
            for moved_node in moved {
                self.queue_moved(moved_node);
            }
            self.queue(node, ButtonCheck::Refresh);
        }
    }

    /// Unpark a reparented button while preserving any stronger parked check
    /// (such as `Refresh` queued during a global revision/environment change).
    fn queue_moved(&mut self, node: NodeId) {
        let mut check = ButtonCheck::Compare as u32;
        if !self.parked_on.is_empty() {
            if let Some(parked) = self.unpark(node) {
                check = check.max(parked);
            }
        }
        merge_check(&mut self.pending, node, check);
    }

    #[cfg(test)]
    pub(super) fn record_count(&self) -> usize {
        self.records.len()
    }

    fn record(&self, node: NodeId) -> Option<&ButtonRecord> {
        let index = *self.controls.get(&node)?;
        self.records.get(index as usize).map(|(_, r)| r)
    }

    fn place_record(&mut self, node: NodeId, index: &mut u32, record: ButtonRecord) {
        if let Some((_, held)) = self.records.get_mut(*index as usize) {
            *held = record;
        } else {
            *index = u32::try_from(self.records.len()).expect("button records fit in u32");
            self.records.push((node, record));
            *self
                .controls
                .get_mut(&node)
                .expect("button record has an index") = *index;
        }
    }

    #[cold]
    #[inline(never)]
    fn wake(&mut self, scope: NodeId) {
        let Some(index) = self.parked.remove(&scope) else {
            return;
        };
        let (_, checks) = self.groups.swap_remove(index as usize);
        if let Some((moved, _)) = self.groups.get(index as usize) {
            *self
                .parked
                .get_mut(moved)
                .expect("parked scope has an index") = index;
        }
        for (node, check) in checks {
            self.parked_on.remove(&node);
            merge_check(&mut self.pending, node, check);
        }
    }

    fn park(&mut self, scope: NodeId, node: NodeId, check: u32) {
        let index = *self.parked.entry(scope).or_insert_with(|| {
            let index = u32::try_from(self.groups.len()).expect("parked scopes fit in u32");
            self.groups.push((scope, Checks::default()));
            index
        });
        self.parked_on.insert(node, scope);
        merge_check(&mut self.groups[index as usize].1, node, check);
    }

    #[cold]
    #[inline(never)]
    fn unpark(&mut self, node: NodeId) -> Option<u32> {
        let scope = self.parked_on.remove(&node)?;
        let index = self.parked[&scope] as usize;
        let checks = &mut self.groups[index].1;
        let check = checks.remove(&node);
        if checks.is_empty() {
            self.wake(scope);
        }
        check
    }

    #[cfg(test)]
    pub(super) fn scratch_capacity(&self) -> usize {
        self.pending.capacity() + self.dirty.capacity() + self.widths_changed.capacity()
    }

    fn queue(&mut self, node: NodeId, check: ButtonCheck) {
        merge_check(&mut self.pending, node, check as u32);
    }

    pub(super) fn layout_leaf(
        &mut self,
        node: NodeId,
        inputs: LayoutInput,
        arena: &NodeArena,
        slot: Option<u32>,
    ) -> Option<(&mut ButtonRecord, &mut Checks)> {
        let index = *self.controls.get(&node)?;
        let (_, record) = self.records.get_mut(index as usize)?;
        if !slot.is_some_and(|slot| arena.is_native_button(slot)) {
            return None;
        }
        // Only final layout writes the published containing width; ComputeSize
        // probes resolve against their own call's `inputs.parent_size.width`.
        if inputs.run_mode == taffy::tree::RunMode::PerformLayout
            && (!record.width_published || record.parent_width != inputs.parent_size.width)
        {
            record.parent_width = inputs.parent_size.width;
            record.width_published = true;
            self.widths_changed.insert(node);
        }
        Some((record, &mut self.pending))
    }
}

pub(super) fn merge_check(pending: &mut Checks, node: NodeId, check: u32) {
    let held = pending.entry(node).or_insert(check);
    *held = (*held).max(check);
}

#[derive(Clone, PartialEq)]
struct GlobalContext {
    env_base: crate::Env,
    revision: u64,
    root_font_bits: u32,
    bold: bool,
    language: String,
    system_stacks: Vec<bool>,
    column: crate::style::metrics::Column,
}

impl GlobalContext {
    fn of(arena: &NodeArena, revision: u64) -> Self {
        let mut env_base = arena.env().clone();
        env_base.viewport_width = 0.0;
        env_base.viewport_height = 0.0;
        Self {
            env_base,
            revision,
            root_font_bits: arena.root_font_size().to_bits(),
            bold: arena.bold_text,
            language: arena.document_language.clone(),
            system_stacks: arena.system_stacks.clone(),
            column: crate::style::metrics::column(),
        }
    }

    fn matches(&self, arena: &NodeArena, revision: u64) -> bool {
        self.revision == revision
            && self.root_font_bits == arena.root_font_size().to_bits()
            && self.bold == arena.bold_text
            && self.column == crate::style::metrics::column()
            && self.language == arena.document_language
            && (!arena.bold_text || self.system_stacks == arena.system_stacks)
            && self.env_base.eq_without_viewport(arena.env())
    }
}

fn viewport_key(arena: &NodeArena) -> (u32, u32) {
    let env = arena.env();
    (env.viewport_width.to_bits(), env.viewport_height.to_bits())
}

#[derive(Clone, Copy)]
struct OfferInput {
    width: AxisOffer,
    parent_width: Option<f32>,
    width_basis: f32,
    height_basis: f32,
}

impl OfferInput {
    fn natural(parent_width: Option<f32>) -> Self {
        Self {
            width: AxisOffer::MaxContent,
            parent_width,
            width_basis: 0.0,
            height_basis: 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ButtonOffer {
    width: AxisOffer,
    geometry: [f32; 8],
}

impl ButtonOffer {
    fn of(request: &ButtonMeasureRequest) -> Self {
        let s = &request.style.button;
        Self {
            width: request.width,
            geometry: [
                s.padding_top.clone(),
                s.padding_right.clone(),
                s.padding_bottom.clone(),
                s.padding_left.clone(),
                s.border_radius_top_left.clone(),
                s.border_radius_top_right.clone(),
                s.border_radius_bottom_right.clone(),
                s.border_radius_bottom_left.clone(),
            ]
            .map(|d| match d {
                crate::Dimension::Points(n) => n,
                _ => unreachable!("button geometry is resolved before measurement"),
            }),
        }
    }
}

#[derive(Clone)]
pub(super) struct ButtonRecord {
    env: crate::Env,
    request: ButtonMeasureRequest,
    // Resolved geometry keys let natural and Taffy max-content probes share an
    // entry without percentages; `OfferInput` lets declined re-probes re-resolve.
    answers: Vec<(ButtonOffer, OfferInput, Option<ButtonMeasure>)>,
    parent_width: Option<f32>,
    width_published: bool,
    evicted: bool,
    pub(super) provisional: bool,
    supported: bool,
}

fn build_request(arena: &NodeArena, slot: u32) -> ButtonMeasureRequest {
    ButtonMeasureRequest {
        face: arena.press_face(slot).expect("button"),
        style: arena.button_face_style_unresolved(slot).expect("button"),
        button_style: arena
            .props(slot)
            .str(PropId::ButtonStyle)
            .map(str::to_owned),
        width: AxisOffer::MaxContent,
    }
}

impl ButtonRecord {
    #[inline(never)]
    fn answer(
        &mut self,
        measurer: &mut dyn TextMeasurer,
        input: OfferInput,
    ) -> Option<ButtonMeasure> {
        let mut request = self.request.clone();
        request.width = input.width;
        request.style.resolve_geometry(
            &self.env,
            input.parent_width,
            Frame {
                width: input.width_basis,
                height: input.height_basis,
                ..Frame::default()
            },
        );
        let offer = ButtonOffer::of(&request);
        if let Some((_, _, answer)) = self.answers.iter().find(|(held, _, _)| *held == offer) {
            return *answer;
        }
        let answer = measurer.button_measure(&request);
        self.provisional |= answer.is_some_and(|a| a.provisional);
        if answer.is_none_or(|a| a.is_valid() && !a.provisional) {
            if self.answers.len() == LEAF_OFFERS {
                self.answers.remove(0);
                self.evicted = true;
            }
            self.answers.push((offer, input, answer));
        }
        answer
    }
}

fn is_group_or_alert(arena: &NodeArena, slot: u32) -> bool {
    let props = arena.props(slot);
    matches!(
        props.str(PropId::AccessibilityRole),
        Some("radiogroup" | "tablist" | "alertdialog")
    ) || props.str(PropId::SemanticTag) == Some("dialog")
        || arena.neutral_alert(slot)
        || arena.alert_group(slot)
}

fn is_alert(arena: &NodeArena, slot: u32) -> bool {
    let props = arena.props(slot);
    props.str(PropId::AccessibilityRole) == Some("alertdialog")
        || props.str(PropId::SemanticTag) == Some("dialog")
        || arena.neutral_alert(slot)
        || arena.alert_group(slot)
}

fn queue_members(work: &mut ButtonWork, slot: u32) {
    if let Some(members) = work.index.members(slot) {
        members.for_each(|member| {
            merge_check(&mut work.pending, member, ButtonCheck::Compare as u32);
        });
    }
}

#[inline(never)]
fn compare_button_ancestors(work: &mut ButtonWork, arena: &NodeArena, slot: u32) {
    let mut at = Some(slot);
    while let Some(s) = at {
        if arena.is_native_button(s) {
            if let Some(node) = arena.taffy(s) {
                if work.controls.contains_key(&node) {
                    merge_check(&mut work.pending, node, ButtonCheck::Compare as u32);
                }
            }
            if let Some(parent) = arena.parent(s) {
                if is_group_or_alert(arena, parent) {
                    queue_members(work, parent);
                }
            }
        }
        at = arena.parent(s);
    }
}

impl LayoutTree {
    pub(crate) fn button_containing_width(&self, node: NodeId) -> Option<Option<f32>> {
        self.button_work
            .as_ref()?
            .record(node)
            .map(|r| r.parent_width)
    }

    #[cfg(test)]
    pub(crate) fn button_scratch_capacity(&self) -> usize {
        self.button_work
            .as_deref()
            .map_or(0, ButtonWork::scratch_capacity)
    }

    pub(crate) fn has_button_work(&self) -> bool {
        self.button_work.is_some()
    }

    pub(super) fn index_mapped_buttons(&mut self, arena: &NodeArena) {
        if self.button_work.is_some() || !arena.has_type(NodeType::Control) {
            return;
        }
        let mut work = None;
        for (&node, &slot) in &self.slots {
            if arena.is_native_button(slot) {
                let work: &mut Box<ButtonWork> = work.get_or_insert_with(Default::default);
                work.register(arena, slot, node);
            }
        }
        self.button_work = work;
    }

    pub(super) fn observe_button_kind(&mut self, arena: &NodeArena, slot: u32, node: NodeId) {
        if arena.is_native_button(slot) {
            self.button_work
                .get_or_insert_with(Default::default)
                .register(arena, slot, node);
        } else if self
            .button_work
            .as_ref()
            .is_some_and(|w| w.controls.contains_key(&node))
        {
            if let Some(work) = &mut self.button_work {
                work.widths_removed.push(slot);
            }
            self.remove_button(node);
            self.mark_dirty(node);
        }
    }

    pub(super) fn remove_button(&mut self, node: NodeId) {
        if let Some(work) = &mut self.button_work {
            if let Some(&slot) = self.slots.get(&node) {
                work.remove(node, slot);
            } else {
                work.root_viewports.remove(&node);
                work.dirty.remove(&node);
                work.wake(node);
            }
            if work.is_idle_empty() {
                self.button_work = None;
            }
        }
    }

    pub(crate) fn observe_button_edit(&mut self, arena: &NodeArena, slot: u32) {
        let Some(work) = &mut self.button_work else {
            return;
        };
        let own = arena.taffy(slot);
        if let Some(members) = work.index.observe(arena, slot) {
            members.for_each(|node| {
                if Some(node) != own {
                    merge_check(&mut work.pending, node, ButtonCheck::Compare as u32);
                }
            });
        }
        compare_button_ancestors(work, arena, slot);
        if let Some(parent) = arena.parent(slot) {
            if is_alert(arena, parent) {
                queue_members(work, parent);
            }
        }
    }

    pub(crate) fn button_slot_moved(&mut self, arena: &NodeArena, slot: u32) {
        let Some(work) = &mut self.button_work else {
            return;
        };
        if !work.index.has(slot) {
            return;
        }
        let mut moved = Vec::new();
        work.index.moved(arena, slot, &mut moved);
        for node in moved {
            work.queue_moved(node);
        }
    }

    #[cfg(test)]
    pub(crate) fn button_storage_capacities(&self) -> (usize, usize) {
        self.button_work
            .as_deref()
            .map_or((0, 0), |w| (w.controls.capacity(), w.records.capacity()))
    }

    pub(crate) fn button_index_has(&self, slot: u32) -> bool {
        self.button_work.as_ref().is_some_and(|w| w.index.has(slot))
    }

    pub(super) fn clear_button_parent_width(&mut self, node: NodeId) {
        let mut dirty = false;
        if let Some(work) = &mut self.button_work {
            work.widths_changed.remove(&node);
            if let Some(&index) = work.controls.get(&node) {
                if let Some((_, record)) = work.records.get_mut(index as usize) {
                    if record.width_published || record.parent_width.is_some() {
                        record.parent_width = None;
                        record.width_published = false;
                        dirty = true;
                    }
                }
            }
        }
        if dirty {
            // Dirty the disconnected engine node so moving back out of a Control
            // runs PerformLayout and republishes its containing width.
            self.mark_dirty(node);
        }
    }

    pub(crate) fn mark_all_button_widths_changed(&mut self) {
        let Some(work) = &mut self.button_work else {
            return;
        };
        for &(node, _) in &work.records {
            work.widths_changed.insert(node);
        }
    }

    pub(super) fn wake_button_scope(&mut self, node: NodeId, display: taffy::Display) {
        if let Some(work) = self
            .button_work
            .as_mut()
            .filter(|work| !work.parked.is_empty())
        {
            if display != taffy::Display::None
                && self
                    .taffy
                    .style(node)
                    .is_ok_and(|before| before.display == taffy::Display::None)
            {
                work.wake(node);
            }
        }
    }

    pub(super) fn wake_button_children(&mut self, children: &[NodeId]) {
        if let Some(work) = self
            .button_work
            .as_mut()
            .filter(|work| !work.parked.is_empty())
        {
            for &child in children {
                work.wake(child);
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn button_children_changing(
        &mut self,
        arena: &NodeArena,
        slot: u32,
        parent: NodeId,
        table_held: bool,
        children: &[NodeId],
    ) {
        let Some(work) = &mut self.button_work else {
            return;
        };
        if is_group_or_alert(arena, slot) {
            queue_members(work, slot);
        }
        let mut moved = Vec::new();
        if table_held {
            for &child in arena.children(slot) {
                if work
                    .index
                    .parent_of(child)
                    .is_some_and(|held| held != Some(slot))
                {
                    work.index.moved(arena, child, &mut moved);
                    for &node in &moved {
                        work.queue_moved(node);
                    }
                }
            }
            return;
        }
        let incoming = children
            .iter()
            .copied()
            .filter(|&n| self.taffy.parent(n) != Some(parent));
        let outgoing = work.index.has(slot).then(|| self.taffy.child_ids(parent));
        let outgoing = outgoing.into_iter().flatten().filter(|n| {
            self.slots
                .get(n)
                .is_some_and(|&s| arena.parent(s) != Some(slot) || arena.blocks.holds(s))
        });
        for child in incoming.chain(outgoing) {
            if let Some(&source) = self.slots.get(&child) {
                if work.index.has(source) {
                    work.index.moved(arena, source, &mut moved);
                    for &node in &moved {
                        work.queue_moved(node);
                    }
                }
            }
        }
    }

    pub(super) fn prepare_buttons(
        &mut self,
        root: NodeId,
        arena: &NodeArena,
        measurer: &mut dyn TextMeasurer,
    ) -> Result<(), LayoutError> {
        #[cfg(test)]
        {
            self.probes.button_slots = 0;
            self.probes.button_probes = 0;
            self.probes.button_clears = 0;
        }
        if !self.raw_leaves.is_empty() {
            let raw: Vec<NodeId> = self.raw_leaves.iter().copied().collect();
            for node in raw {
                if let Some(&slot) = self.slots.get(&node) {
                    self.observe_button_kind(arena, slot, node);
                    if arena.is_native_button(slot) {
                        if let Some(work) = &mut self.button_work {
                            work.queue(node, ButtonCheck::Compare);
                        }
                    }
                }
            }
        }
        let Some(work) = &mut self.button_work else {
            #[cfg(any(debug_assertions, test))]
            self.shadow_check_buttons(root, arena);
            return Ok(());
        };
        let root_visible = self
            .taffy
            .style(root)
            .is_ok_and(|style| style.display != taffy::Display::None);
        if root_visible {
            work.wake(root);
        }
        let mut pending = take_scratch_map(&mut work.pending);
        for node in take_scratch_set(&mut work.dirty) {
            if let Some(&slot) = self.slots.get(&node) {
                compare_button_ancestors(work, arena, slot);
            }
        }
        for (node, check) in take_scratch_map(&mut work.pending) {
            merge_check(&mut pending, node, check);
        }
        let revision = measurer.measure_revision();
        let viewport = viewport_key(arena);
        let global_refresh = work
            .global_context
            .as_ref()
            .is_none_or(|ctx| !ctx.matches(arena, revision));
        if global_refresh {
            work.global_context = Some(GlobalContext::of(arena, revision));
            work.root_viewports.clear();
            work.root_viewports.insert(root, viewport);
            work.parked_on.clear();
            work.parked.clear();
            work.groups.clear();
            pending.clear();
            pending.extend(
                work.controls
                    .keys()
                    .map(|&node| (node, ButtonCheck::Refresh as u32)),
            );
        } else if work.root_viewports.get(&root) != Some(&viewport) {
            work.root_viewports.insert(root, viewport);
            if let Some(&root_slot) = self.slots.get(&root) {
                if let Some(members) = work.index.members(root_slot) {
                    members.for_each(|node| {
                        merge_check(&mut pending, node, ButtonCheck::Compare as u32);
                    });
                }
            }
        }
        for (node, check) in pending {
            let work = self.button_work.as_ref().unwrap();
            let Some(&index) = work.controls.get(&node) else {
                continue;
            };
            #[cfg(test)]
            {
                self.probes.button_slots += 1;
            }
            let slot = self.slots[&node];
            let mut scope = node;
            while scope != root
                && self
                    .taffy
                    .style(scope)
                    .is_ok_and(|s| s.display != taffy::Display::None)
            {
                let Some(parent) = self.taffy.parent(scope) else {
                    break;
                };
                scope = parent;
            }
            let check = if work.parked_on.contains_key(&node) {
                let work = self.button_work.as_mut().unwrap();
                check.max(work.unpark(node).expect("parked button has a check"))
            } else {
                check
            };
            if scope != root || !root_visible {
                self.button_work.as_mut().unwrap().park(scope, node, check);
                continue;
            }
            let work = self.button_work.as_ref().unwrap();
            let previous = work.records.get(index as usize).map(|(_, record)| record);
            let inputs = if check >= ButtonCheck::Compare as u32 || previous.is_none() {
                let next = build_request(arena, slot);
                let env = arena.env_of(slot);
                (check == ButtonCheck::Refresh as u32
                    || previous.is_none_or(|record| record.request != next || record.env != *env))
                .then(|| (next, env.into_owned()))
            } else {
                None
            };
            if inputs.is_some() || previous.is_some_and(|r| r.provisional) {
                self.prepare_button(arena, measurer, node, slot, index, inputs)?;
            }
        }
        #[cfg(any(debug_assertions, test))]
        self.shadow_check_buttons(root, arena);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn prepare_button(
        &mut self,
        arena: &NodeArena,
        measurer: &mut dyn TextMeasurer,
        node: NodeId,
        slot: u32,
        mut index: u32,
        inputs: Option<(ButtonMeasureRequest, crate::Env)>,
    ) -> Result<(), LayoutError> {
        let work = self.button_work.as_mut().unwrap();
        let previous = work.records.get(index as usize).map(|(_, record)| record);
        let was_supported = previous.is_some_and(|r| r.supported);
        let was_evicted = previous.is_some_and(|r| r.evicted);
        let first_request = previous.is_none();
        let previous_width = previous
            .map(|r| r.parent_width)
            .or_else(|| arena.button_bases.get(&slot).copied());
        let parent_width = previous_width.flatten();
        let natural = OfferInput::natural(parent_width);
        let mut prior = [None; LEAF_OFFERS];
        if let Some((_, previous)) = work.records.get_mut(index as usize) {
            if !was_supported && !was_evicted {
                for (copy, &(_, input, _)) in prior.iter_mut().zip(&previous.answers) {
                    *copy = Some(input);
                }
            }
            previous.answers.clear();
            previous.evicted = false;
            previous.provisional = false;
            previous.supported = false;
            if let Some((request, env)) = inputs {
                previous.request = request;
                previous.env = env;
            }
        } else {
            let (request, env) = inputs.expect("new button has measure inputs");
            work.place_record(
                node,
                &mut index,
                ButtonRecord {
                    env,
                    request,
                    answers: Vec::with_capacity(LEAF_OFFERS),
                    parent_width,
                    width_published: true,
                    evicted: false,
                    provisional: false,
                    supported: false,
                },
            );
            work.widths_changed.insert(node);
        }
        let record = &mut work.records[index as usize].1;
        #[cfg(test)]
        {
            self.probes.button_probes += 1;
        }
        for input in std::iter::once(natural).chain(prior.into_iter().flatten()) {
            let answer = record.answer(measurer, input);
            if answer.is_some_and(|a| !a.is_valid()) {
                return Err(LayoutError::InvalidButtonMeasure(arena.local_id(slot)));
            }
            record.supported |= answer.is_some();
        }
        self.provisional_chrome |= record.provisional;
        // Repeated declines across complete offer coverage preserve the fallback layout.
        let clear = first_request || was_supported || was_evicted || record.supported;
        if record.provisional {
            work.queue(node, ButtonCheck::Retry);
        }
        if clear {
            #[cfg(test)]
            {
                self.probes.button_clears += 1;
            }
            self.mark_dirty(node);
        }
        Ok(())
    }

    pub(super) fn publish_button_widths(&mut self, arena: &mut NodeArena) {
        #[cfg(test)]
        {
            self.probes.button_width_writes = 0;
        }
        let Some(work) = &mut self.button_work else {
            return;
        };
        for slot in std::mem::take(&mut work.widths_removed) {
            if arena.button_bases.remove(&slot).is_some() {
                #[cfg(test)]
                {
                    self.probes.button_width_writes += 1;
                }
            }
        }
        for node in take_scratch_set(&mut work.widths_changed) {
            let Some(&slot) = self.slots.get(&node) else {
                continue;
            };
            let Some(&index) = work.controls.get(&node) else {
                continue;
            };
            let Some((_, record)) = work.records.get(index as usize) else {
                continue;
            };
            let width = record.parent_width;
            if arena.button_bases.get(&slot) == Some(&width) {
                continue;
            }
            #[cfg(test)]
            {
                self.probes.button_width_writes += 1;
            }
            arena.button_bases.insert(slot, width);
        }
        if work.is_idle_empty() {
            self.button_work = None;
        }
    }

    #[cfg(any(debug_assertions, test))]
    fn shadow_check_buttons(&self, root: NodeId, arena: &NodeArena) {
        if self.slots.len() > 512 {
            return;
        }
        for (&node, &slot) in &self.slots {
            if !arena.is_native_button(slot) {
                continue;
            }
            let mut at = Some(node);
            let mut visible = false;
            while let Some(n) = at {
                if self
                    .taffy
                    .style(n)
                    .is_ok_and(|s| s.display == taffy::Display::None)
                {
                    break;
                }
                if n == root {
                    visible = true;
                    break;
                }
                at = self.taffy.parent(n);
            }
            if !visible {
                continue;
            }
            let work = self
                .button_work
                .as_ref()
                .expect("visible native button must have button_work");
            assert!(
                !work.parked_on.contains_key(&node),
                "visible native button {slot} remained parked"
            );
            let record = work
                .record(node)
                .unwrap_or_else(|| panic!("visible native button {slot} missing ButtonRecord"));
            let expected_request = build_request(arena, slot);
            let expected_env = arena.env_of(slot);
            assert_eq!(
                record.request, expected_request,
                "stale ButtonMeasureRequest for slot {slot}"
            );
            for (parent_w, frame) in [
                (record.parent_width, crate::Frame::default()),
                (
                    Some(200.0),
                    crate::Frame {
                        x: 0.0,
                        y: 0.0,
                        width: 100.0,
                        height: 40.0,
                    },
                ),
            ] {
                let mut held = record.request.style.clone();
                held.resolve_geometry(&record.env, parent_w, frame);
                let mut fresh = expected_request.style.clone();
                fresh.resolve_geometry(&expected_env, parent_w, frame);
                assert_eq!(
                    held, fresh,
                    "stale button Env geometry for slot {slot} at parent_w={parent_w:?}"
                );
            }
            if let Some(&pending_check) = work.pending.get(&node) {
                assert!(
                    pending_check == ButtonCheck::Retry as u32 && record.provisional,
                    "unexpected pending button check {pending_check} for slot {slot} (provisional={})",
                    record.provisional
                );
            }
        }
    }
}

fn take_scratch_map<K, V>(map: &mut IdMap<K, V>) -> IdMap<K, V> {
    if map.is_empty() {
        if map.capacity() > SCRATCH_RELEASE_CAP {
            *map = IdMap::default();
        }
        return IdMap::default();
    }
    std::mem::take(map)
}

fn take_scratch_set<K>(set: &mut IdSet<K>) -> IdSet<K> {
    if set.is_empty() {
        if set.capacity() > SCRATCH_RELEASE_CAP {
            *set = IdSet::default();
        }
        return IdSet::default();
    }
    std::mem::take(set)
}

/// The host sizes a border box; Taffy's callback sizes its content box.
/// Geometry is resolved against the call's containing width, never a prior pass's.
pub(super) fn measure(
    record: &mut ButtonRecord,
    parent_width: Option<f32>,
    measurer: &mut dyn TextMeasurer,
    known: Size<Option<f32>>,
    space: Size<AvailableSpace>,
    inset: taffy::Rect<f32>,
) -> Option<ButtonMeasure> {
    let horizontal = inset.left + inset.right;
    let width = known.width.map_or_else(
        || match space.width {
            AvailableSpace::Definite(w) => AxisOffer::Definite(w + horizontal),
            AvailableSpace::MinContent => AxisOffer::MinContent,
            AvailableSpace::MaxContent => AxisOffer::MaxContent,
        },
        |w| AxisOffer::Definite(w + horizontal),
    );
    let input = OfferInput {
        width,
        parent_width,
        width_basis: known.width.map_or(0.0, |w| w + horizontal),
        height_basis: known.height.map_or(0.0, |h| h + inset.top + inset.bottom),
    };
    let answer = record.answer(measurer, input);
    record.supported |= answer.is_some();
    answer
}

impl crate::style::wide::Colors for ButtonRecord {
    fn colors(&self, m: &mut crate::style::wide::WideMark) {
        let style = &self.request.style;
        style.title.colors(m);
        style.subtitle.colors(m);
        style.symbol.colors(m);
        style.button.colors(m);
        if let Some(badge) = &self.request.face.item_badge {
            badge.background.colors(m);
            badge.foreground.colors(m);
        }
    }
}

impl LayoutTree {
    /// Mark the colours its button records hold.
    pub(crate) fn wide_colors(&self, m: &mut crate::style::wide::WideMark) {
        use crate::style::wide::Colors;
        if let Some(work) = &self.button_work {
            for (_, record) in &work.records {
                record.colors(m);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Host(usize);
    impl TextMeasurer for Host {
        fn measure(&mut self, _: &crate::TextMeasureRequest<'_>) -> TextMetrics {
            TextMetrics::default()
        }
        fn button_measure(&mut self, r: &ButtonMeasureRequest) -> Option<ButtonMeasure> {
            self.0 += 1;
            Some(ButtonMeasure {
                width: match r.width {
                    AxisOffer::Definite(w) => w,
                    _ => 100.0,
                },
                height: 30.0,
                provisional: false,
            })
        }
    }
    #[test]
    fn cached_offers_keep_constant_allocation_and_compact_storage() {
        let mut kernel = crate::Kernel::with_monospace();
        kernel
            .apply(
                0,
                1,
                &[
                    crate::Op::CreateView {
                        id: 1,
                        node_type: NodeType::Control,
                    },
                    crate::Op::SetProp {
                        id: 1,
                        prop: PropId::Type,
                        value: crate::PropValue::Str("button".into()),
                    },
                ],
            )
            .unwrap();
        let arena = kernel.node(1).unwrap().arena;
        let slot = arena.slot_of(1).unwrap();
        let mut record = ButtonRecord {
            env: arena.env_of(slot).into_owned(),
            request: build_request(arena, slot),
            answers: Vec::with_capacity(LEAF_OFFERS),
            parent_width: None,
            width_published: true,
            evicted: false,
            provisional: false,
            supported: true,
        };
        let mut host = Host(0);
        let natural = OfferInput::natural(None);
        let first = record.answer(&mut host, natural);
        assert!(first.is_some());
        assert_eq!(host.0, 1);
        assert_eq!(record.answer(&mut host, natural), first);
        assert_eq!(host.0, 1, "an unchanged offer does not call the host again");
        let capacity = record.answers.capacity();
        for width in 1..=LEAF_OFFERS * 2 {
            record.answer(
                &mut host,
                OfferInput {
                    width: AxisOffer::Definite(width as f32),
                    ..natural
                },
            );
        }
        assert!(
            std::mem::size_of_val(record.answers.as_slice()) <= LEAF_OFFERS * 96,
            "offers must not retain a full face/style record: {} bytes",
            std::mem::size_of_val(record.answers.as_slice())
        );
        assert_eq!(
            record.answers.capacity(),
            capacity,
            "offers must not grow the allocation"
        );
    }
}
