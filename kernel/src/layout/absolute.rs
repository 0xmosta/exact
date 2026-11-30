//! A change inside an absolutely positioned box replays at its containing
//! block. What such a box and everything in it are sized by asks nothing of
//! the block's other content, and nothing the block's ancestors asked of the
//! block (its intrinsic sizes, its baselines) reads an absolutely positioned
//! child, so replaying the block's saved final layout settles the change, and
//! the ancestors keep their caches unless the replay's output differs, its
//! scrollable overflow included. A step strip's playhead dot, made and
//! dropped in another cell eight times a second, laid the whole page out
//! each time, through every fit-content probe on the way up. A box its
//! insets alone moved is placed without even the block's layout, where Taffy
//! can say where that layout would put it (`place_moved`).
use super::*;

/// What changed since the last layout that decides it.
#[derive(Debug, Default, Clone)]
pub(super) struct Changes {
    /// Each parent's children in flow before its first child-list change.
    before: IdMap<NodeId, Vec<NodeId>>,
    /// Boxes made since: no flow held them.
    made: IdSet<NodeId>,
    /// Boxes already laid out whose position changed: they may have joined
    /// or left their parent's flow.
    repositioned: IdSet<NodeId>,
    /// Boxes marked dirty for their own content (a text, an intrinsic size).
    dirtied: IdSet<NodeId>,
    /// Boxes an absolutely positioned child of which only moved (`placed`).
    placed: IdSet<NodeId>,
    /// Absolutely positioned boxes their insets alone moved, which Taffy may
    /// place without their containing block's layout (`place_moved`).
    pub(super) moved: IdSet<NodeId>,
    /// What `sort_moved` left to `place_moved` in this layout.
    sorted: Option<Moved>,
    /// The containing blocks this layout's changes replay at, which keep
    /// their flow's layout (`mark_contained`).
    pub(super) placing: IdSet<NodeId>,
    /// Boxes whose engine style changed in its size alone since the last
    /// layout (`resized_alone`).
    pub(super) resized: IdSet<NodeId>,
    /// The boundaries whose replay may place such children of theirs alone,
    /// their flow otherwise kept (Taffy's patch 96).
    pub(super) resizing: IdSet<NodeId>,
    /// The boundaries the last layout replayed that kept their flow.
    #[cfg(test)]
    pub(super) placed_alone: usize,
}

/// Whether two layouts of one box reach as far in its parent's scrollable
/// overflow: their border box and their overflow past it agree (Taffy's
/// `compute_scrollable_overflow_contribution`). Overflow inside the border
/// box reaches no further.
pub(super) fn same_reach(a: &taffy::tree::LayoutOutput, b: &taffy::tree::LayoutOutput) -> bool {
    let reach = |o: &taffy::tree::LayoutOutput| {
        let r = o.scrollable_overflow_rect.rect();
        [
            r.left.min(0.0).to_bits(),
            r.right.max(o.size.width).to_bits(),
            r.top.min(0.0).to_bits(),
            r.bottom.max(o.size.height).to_bits(),
        ]
    };
    a.size == b.size
        && a.scrollable_overflow_rect.is_reversed() == b.scrollable_overflow_rect.is_reversed()
        && reach(a) == reach(b)
}

impl Changes {
    pub(super) fn clear(&mut self) {
        self.before.clear();
        self.made.clear();
        self.repositioned.clear();
        self.dirtied.clear();
        self.placed.clear();
    }
}

impl LayoutTree {
    /// `children` in their parent's flow, a bar among them: it is laid out
    /// absolutely, and its depth is in its parent's size (LLP 1123 D12).
    fn in_flow(&self, children: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
        children
            .filter(|c| {
                self.taffy
                    .style(*c)
                    .is_ok_and(|s| !s.position.is_out_of_flow() || s.rare.bar.is_some())
            })
            .collect()
    }

    /// What a boundary replays: a containing block's saved final layout
    /// whatever its ancestors asked of it (its overflow, which reaches them,
    /// is compared after), else the record while they asked nothing else.
    pub(super) fn replay_record(
        &self,
        node: NodeId,
        block: bool,
    ) -> Option<(LayoutInput, taffy::tree::LayoutOutput)> {
        match block {
            true => self.taffy.saved_layout(node),
            false => self.taffy.last_layout_input(node),
        }
    }

    /// Clear caches from `node` up to `boundary`, inclusive, or, where
    /// `boundary` is the containing block `node`'s change is confined to
    /// (`absolute_boundary`), up to the box it holds absolutely alone: the
    /// block's flow keeps its layout, and its replay lays out only what it
    /// holds so (`replay`). A `resized` item clears its own alone.
    pub(super) fn mark_contained(
        &mut self,
        node: NodeId,
        boundary: NodeId,
        block: bool,
        resized: bool,
    ) {
        if resized {
            self.absolute.resizing.insert(boundary);
            return self.taffy.mark_dirty_to(node, node);
        }
        if !block {
            return self.taffy.mark_dirty_to(node, boundary);
        }
        let mut below = node;
        while let Some(parent) = self.taffy.parent(below).filter(|&p| p != boundary) {
            below = parent;
        }
        if node != boundary {
            self.taffy.mark_dirty_to(node, below);
        }
    }

    /// Whether `style`, `node`'s new engine style, differs from its current
    /// one in its size across its parent's main axis alone (along it, an
    /// item's size moves its siblings), and every change since the last
    /// layout did.
    pub(super) fn resized_alone(&self, node: NodeId, style: &mut taffy::Style) -> bool {
        let Ok(old) = self.taffy.style(node) else {
            return false;
        };
        let Some(parent) = self
            .taffy
            .parent(node)
            .and_then(|p| self.taffy.style(p).ok())
        else {
            return false;
        };
        let alone = !self.deferred.contains_key(&node) || self.absolute.resized.contains(&node);
        let size = std::mem::replace(&mut style.size, old.size);
        use taffy::FlexDirection::{Row, RowReverse};
        let main = match parent.flex_direction {
            Row | RowReverse => size.width == old.size.width,
            _ => size.height == old.size.height,
        };
        let alone = alone && main && size != old.size && *style == *old;
        style.size = size;
        alone
    }

    /// `node`'s insets alone changed, to `inset`. No box's own layout reads
    /// its insets but for which of them are `auto` (Taffy's flexbox, patch
    /// 44), so while those stay, `node` keeps its caches and is placed again
    /// by its parent's layout. Its engine style is its own and changed in
    /// place, not shared: a moving box's differs every frame, so sharing it
    /// only hashed it.
    pub(super) fn placed(&mut self, node: NodeId, inset: taffy::Rect<taffy::LengthPercentageAuto>) {
        let held = self.taffy.style_rc_mut(node);
        let autos = |r: &taffy::Rect<taffy::LengthPercentageAuto>| {
            [r.top, r.right, r.bottom, r.left].map(|side| side.is_auto())
        };
        let kept = autos(&held.inset) == autos(&inset);
        let absolute = held.position == taffy::Position::Absolute;
        match Rc::get_mut(held) {
            Some(own) => own.inset = inset,
            None => {
                let mut own = taffy::Style::clone(held);
                own.inset = inset;
                *held = Rc::new(own);
            }
        }
        match self.taffy.parent(node).filter(|_| kept) {
            Some(parent) => {
                // An absolutely positioned child moving reads nothing of
                // its parent's flow (`only_absolute_children`).
                if absolute {
                    if self.taffy.moves_alone(node) {
                        self.absolute.moved.insert(node);
                        return;
                    }
                    self.absolute.placed.insert(parent);
                }
                self.deferred.entry(parent).or_insert(false);
            }
            None => {
                self.clear_measurements(node);
                self.deferred.insert(node, true);
            }
        }
    }

    /// Whether `node` is under another root than `root`, one laid out before.
    pub(super) fn under_another(&self, node: NodeId, root: NodeId) -> bool {
        let mut top = node;
        while let Some(parent) = self.taffy.parent(top) {
            top = parent;
        }
        top != root && self.offers.contains_key(&top)
    }

    /// Before `parent`'s children change: its children in flow, the first time.
    pub(super) fn children_changing(&mut self, parent: NodeId) {
        if !self.absolute.before.contains_key(&parent) {
            let before = self.in_flow(self.taffy.child_ids(parent));
            self.absolute.before.insert(parent, before);
        }
    }

    /// A box was made, repositioned or dirtied for its own content.
    pub(super) fn made(&mut self, node: NodeId) {
        self.absolute.made.insert(node);
    }
    pub(super) fn repositioned(&mut self, node: NodeId) {
        if !self.absolute.made.contains(&node) {
            self.absolute.repositioned.insert(node);
            // Its parent's flow may have changed, whatever its children are
            // by the layout (a box made absolute, then dropped).
            if let Some(parent) = self.taffy.parent(node) {
                self.absolute.dirtied.insert(parent);
            }
        }
    }
    pub(super) fn dirtied(&mut self, node: NodeId) {
        self.absolute.dirtied.insert(node);
    }

    /// Whether `node`'s only change is to which absolutely positioned
    /// children it has, or where they are.
    fn only_absolute_children(&self, node: NodeId) -> bool {
        let flow = match self.absolute.before.get(&node) {
            Some(before) => self.in_flow(self.taffy.child_ids(node)) == *before,
            None => self.absolute.placed.contains(&node),
        };
        flow && !self.absolute.dirtied.contains(&node)
            && !self
                .taffy
                .child_ids(node)
                .any(|c| self.absolute.repositioned.contains(&c))
    }

    /// The containing block a source's change replays at when the change is
    /// confined to what the block holds absolutely: the source itself, when
    /// only its absolutely positioned children came or went, else the parent
    /// of the nearest absolutely positioned box at or above the source. The
    /// block is a positioned (it contains them) flex or grid container, not
    /// the root, not restyled, repositioned, dirty or on a hoist's path, has a
    /// saved final layout, and is shown under `root`.
    pub(super) fn absolute_boundary(
        &self,
        source: NodeId,
        root: NodeId,
        deferred: &IdMap<NodeId, bool>,
    ) -> Option<NodeId> {
        let restyled = |n| deferred.get(&n) == Some(&true);
        let block = if !restyled(source) && self.only_absolute_children(source) {
            source
        } else {
            let mut at = source;
            // A bar is no out-of-flow box here: its parent's size holds it
            let pos = loop {
                let s = self.taffy.style(at).ok()?;
                if s.position.is_out_of_flow()
                    && s.rare.bar.is_none()
                    && !self.absolute.repositioned.contains(&at)
                {
                    break s.position;
                }
                at = self.taffy.parent(at)?;
            };
            let parent = self.taffy.parent(at)?;
            if pos == taffy::Position::Fixed && !self.fixed_cb(parent) {
                return None;
            }
            parent
        };
        // Static: it does not contain them. A block container's children's
        // margins may collapse through it with its parent's, so only a flex
        // or grid container, a formatting context of its own, replays. The
        // root's replay is the root pass.
        let style = self.taffy.style(block).ok()?;
        if style.position == taffy::Position::Static
            || !matches!(style.display, taffy::Display::Flex | taffy::Display::Grid)
            || block == root
            || restyled(block)
            || self.absolute.repositioned.contains(&block)
            || self.hoist_paths.contains(&block)
            || self.hoist_paths_prior.contains(&block)
            || self.taffy.dirty(block).unwrap_or(true)
            || self.taffy.saved_layout(block).is_none()
        {
            return None;
        }
        self.shown_under(block, root).then_some(block)
    }

    /// Whether no box from `node` up to `root` is hidden.
    fn shown_under(&self, node: NodeId, root: NodeId) -> bool {
        let mut at = Some(node);
        while let Some(n) = at {
            if !self
                .taffy
                .style(n)
                .is_ok_and(|s| s.display != taffy::Display::None)
            {
                return false;
            }
            if n == root {
                return true;
            }
            at = self.taffy.parent(n);
        }
        false
    }

    /// The moved boxes Taffy places in this layout without their containing
    /// block's (`place_moved`): each whose block places them as its absolute
    /// pass would (`places_moved`) and is shown under `root`, neither having
    /// another change queued nor on a hoisted box's way up, while no
    /// exclusion, flow or fragmentation (which read where a box is) exists.
    /// The block's layout places the others, as `placed` left them to it.
    pub(super) fn sort_moved(&mut self, root: NodeId, arena: &NodeArena) {
        let plain =
            arena.exclusion_slots.is_empty() && arena.flow.is_empty() && arena.frag.is_empty();
        let mut blocks: IdMap<NodeId, bool> = IdMap::default();
        let mut kept = Vec::with_capacity(self.absolute.moved.len());
        for node in std::mem::take(&mut self.absolute.moved) {
            let Some(parent) = self.taffy.parent(node) else {
                continue;
            };
            let places = *blocks.entry(parent).or_insert_with(|| {
                plain
                    && !self.deferred.contains_key(&parent)
                    && !self.hoist_paths.contains(&parent)
                    && self.taffy.places_moved(parent)
                    && self.shown_under(parent, root)
            });
            if places && !self.deferred.contains_key(&node) && !self.hoist_paths.contains(&node) {
                kept.push((parent, node));
            } else {
                self.absolute.placed.insert(parent);
                self.deferred.entry(parent).or_insert(false);
            }
        }
        kept.sort_unstable_by_key(|&(block, _)| u64::from(block));
        let alone = self.deferred.is_empty() && !self.taffy.dirty(root).unwrap_or(true);
        self.absolute.sorted = Some(Moved { kept, root, alone });
    }
}

/// The moved boxes [`LayoutTree::sort_moved`] leaves to Taffy, by block.
/// `alone` when nothing else changed, for the debug build's comparison.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
#[derive(Debug, Clone)]
pub(super) struct Moved {
    kept: Vec<(NodeId, NodeId)>,
    root: NodeId,
    alone: bool,
}

/// Place the boxes `sort_moved` kept, a block's at once (`TaffyTree::place_moved`),
/// but in a block another change lays out: that layout places them. A block
/// whose overflow then reaches its parent differently is laid out after all.
/// In debug, where nothing else changed, a copy of the tree lays the blocks
/// out the general way, and each must agree with what was placed.
pub(super) fn place_moved<F>(
    taffy: &mut TaffyTree<MeasureContext>,
    changes: &mut Changes,
    #[cfg_attr(not(debug_assertions), allow(unused_variables))] available: Size<AvailableSpace>,
    #[cfg_attr(not(debug_assertions), allow(unused_variables))] measure: &mut F,
) where
    F: FnMut(
        LayoutInput,
        NodeId,
        Option<&mut MeasureContext>,
        &taffy::Style,
    ) -> taffy::tree::LayoutOutput,
{
    let Some(moved) = changes.sorted.take() else {
        return;
    };
    #[cfg(debug_assertions)]
    let general = (moved.alone && !moved.kept.is_empty()).then(|| taffy.clone());
    for group in moved.kept.chunk_by(|a, b| a.0 == b.0) {
        let block = group[0].0;
        if !taffy.dirty(block).unwrap_or(true)
            && !taffy.place_moved(block, group.iter().map(|&(_, node)| node))
        {
            let _ = taffy.mark_dirty(block);
        }
    }
    // The general way: every block a move dirties, laid out again.
    #[cfg(debug_assertions)]
    if let Some(mut general) = general {
        for &(block, _) in &moved.kept {
            let _ = general.mark_dirty(block);
        }
        let _ = general.compute_layout_with_measure(moved.root, available, &mut *measure);
        for group in moved.kept.chunk_by(|a, b| a.0 == b.0) {
            let block = group[0].0;
            // Laid out after all: its overflow reaches its parent differently.
            if taffy.dirty(block).unwrap_or(true) {
                continue;
            }
            for node in std::iter::once(block).chain(taffy.child_ids(block)) {
                assert_eq!(
                    taffy.unrounded_layout(node),
                    general.unrounded_layout(node),
                    "a block's layout places its moved boxes where Taffy placed them"
                );
            }
            let overflow = |t: &TaffyTree<MeasureContext>| {
                t.saved_layout(block)
                    .map(|(_, o)| o.scrollable_overflow_rect)
            };
            assert_eq!(
                overflow(taffy),
                overflow(&general),
                "a replay reads the overflow"
            );
        }
    }
}
