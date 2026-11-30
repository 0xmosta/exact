//! EXACT PATCH 94: absolutely positioned children their insets alone moved, placed again
//! without their containing block's layout.
//!
//! A block container's absolute pass puts a child whose left and top insets are lengths and
//! whose right and bottom are `auto` at its padding box's origin plus inset plus margin on each
//! axis (CSS 2.1 §10.3.7 and §10.6.4, `common::absolute`'s `solve_axis`). With its width and
//! height given, the child's size reads neither its insets nor the space they leave. So when
//! such children's insets alone changed since the container was laid out, and the container
//! holds nothing in flow, its layout would differ only in their locations and in its own
//! scrollable overflow, the union of its children's contributions: what these write. The
//! caller checks them against that layout in debug (`kernel/src/layout/absolute.rs`).
use crate::compute::common::scrollable_overflow::{
    compute_scrollable_overflow_contribution, finalize_scrollable_overflow, ScrollableOverflowContainer,
};
use crate::geometry::{Point, Rect};
use crate::style::{
    CompactLength, Dimension, Direction, Display, LengthPercentage, LengthPercentageAuto, Overflow, Position,
};
use crate::tree::{NodeId, TaffyTree, TraversePartialTree};

fn length(raw: CompactLength) -> Option<f32> {
    (raw.tag() == CompactLength::LENGTH_TAG).then(|| raw.value())
}

fn side(side: LengthPercentage) -> Option<f32> {
    length(side.into_raw())
}

impl<NodeContext> TaffyTree<NodeContext> {
    /// Whether `node`'s box, absolutely positioned, only moves when its insets change, where
    /// [`Self::place_moved`] puts it: its left and top insets are lengths and its right and
    /// bottom `auto`, its left and top margins lengths or `auto`, its width and height lengths
    /// or percentages, neither bound a sizing keyword, and it is neither a bar nor outset.
    pub fn moves_alone(&self, node: NodeId) -> bool {
        let Ok(s) = self.style(node) else { return false };
        let given = |d: Dimension| matches!(d.tag(), CompactLength::LENGTH_TAG | CompactLength::PERCENT_TAG);
        let margin = |m: LengthPercentageAuto| m.is_auto() || length(m.into_raw()).is_some();
        s.position == Position::Absolute
            && s.display != Display::None
            && s.rare.bar.is_none()
            && s.rare.outset == Rect::ZERO
            && length(s.inset.left.into_raw()).is_some()
            && length(s.inset.top.into_raw()).is_some()
            && s.inset.right.is_auto()
            && s.inset.bottom.is_auto()
            && margin(s.margin.left)
            && margin(s.margin.top)
            && given(s.size.width)
            && given(s.size.height)
            && ![s.min_size.width, s.min_size.height, s.max_size.width, s.max_size.height]
                .iter()
                .any(|d| d.is_sizing_keyword())
    }

    /// Whether `node` places the absolutely positioned children it holds as
    /// [`Self::place_moved`] does: a left-to-right block container (not a replaced box) that
    /// contains them, holds nothing in flow and nothing it is not the parent of, keeps no native
    /// clearance, has no bars and no outset, cuts no columns, whose left and top borders are
    /// lengths, and whose right and bottom padding are too if it is a scroll container.
    pub fn places_moved(&self, node: NodeId) -> bool {
        let Ok(s) = self.style(node) else { return false };
        let scroll = s.overflow.x.is_scroll_container() || s.overflow.y.is_scroll_container();
        matches!(s.display, Display::Block | Display::FlowRoot)
            && s.position != Position::Static
            && s.direction == Direction::Ltr
            && !s.item_is_replaced
            && s.rare.absolute_clearance == Rect::ZERO
            && !s.rare.bars
            && s.rare.outset == Rect::ZERO
            && s.rare.multicol.is_none()
            && side(s.border.left).is_some()
            && side(s.border.top).is_some()
            && (!scroll || side(s.padding.right).is_some() && side(s.padding.bottom).is_some())
            && !self.holds_hoisted(node)
            && self.child_ids(node).all(|child| {
                self.style(child).is_ok_and(|c| c.position == Position::Absolute || c.display == Display::None)
            })
    }

    /// Place `moved`, children of `node` whose insets alone changed since `node`'s layout, where
    /// that layout would, and give `node` the scrollable overflow it would then have. `node`
    /// passes [`Self::places_moved`], each child [`Self::moves_alone`], and nothing else under
    /// `node` changed. False where `node` is dirty or Taffy kept no record of its layout
    /// ([`Self::saved_layout`]), and where its overflow then reaches into its parent's further or
    /// less far than before: its parent's layout reads that, and the caller lays `node` out.
    #[cfg(feature = "content_size")]
    pub fn place_moved(&mut self, node: NodeId, moved: impl IntoIterator<Item = NodeId>) -> bool {
        if self.dirty(node).unwrap_or(true) || self.saved_layout(node).is_none() {
            return false;
        }
        let own = *self.unrounded_layout(node);
        let s = self.style(node).expect("laid out");
        // `compute_inner`'s absolute pass: its area is the padding box less the scrollbar
        // gutter, none on the left or top in left-to-right.
        let origin =
            Point { x: side(s.border.left).unwrap_or_default() + 0.0, y: side(s.border.top).unwrap_or_default() + 0.0 };
        let scroll = s.overflow.x.is_scroll_container() || s.overflow.y.is_scroll_container();
        let end_padding = Rect {
            left: 0.0,
            right: side(s.padding.right).unwrap_or_default(),
            top: 0.0,
            bottom: side(s.padding.bottom).unwrap_or_default(),
        };
        let propagates = !scroll
            && !s.contain.contains_scrollable_overflow()
            && (s.overflow.x == Overflow::Visible || s.overflow.y == Overflow::Visible);
        let margin = |m: LengthPercentageAuto| length(m.into_raw()).unwrap_or(0.0);
        for child in moved {
            let Ok(c) = self.style(child) else { continue };
            let inset = |i: LengthPercentageAuto| length(i.into_raw()).unwrap_or_default();
            // `solve_axis` with a start inset alone: the inset plus the margin, from the area.
            let location = Point {
                x: origin.x + (inset(c.inset.left) + margin(c.margin.left)),
                y: origin.y + (inset(c.inset.top) + margin(c.margin.top)),
            };
            self.set_location(child, location);
        }
        let area = own.size - own.border.sum_axes() - own.scrollbar_size;
        let container = ScrollableOverflowContainer {
            parent_is_scroll_container: scroll,
            parent_size: area,
            reversed: Point { x: false, y: false },
            padding: Rect::ZERO,
        };
        // The absolute pass's union, child by child.
        let mut absolute = Rect::ZERO;
        for child in self.child_ids(node) {
            let Ok(c) = self.style(child) else { continue };
            if c.display == Display::None {
                continue;
            }
            let l = self.unrounded_layout(child);
            let from_area = Point { x: l.location.x - origin.x, y: l.location.y - origin.y };
            absolute = absolute.union(compute_scrollable_overflow_contribution(
                from_area,
                l.size,
                l.scrollable_overflow_rect.rect(),
                l.border,
                c.overflow,
                c.contain,
                &container,
                None,
            ));
        }
        // Nothing in flow adds overflow; a scroll container adds its end padding to none.
        let inflow = if scroll { end_padding } else { Rect::ZERO };
        let rect = finalize_scrollable_overflow(inflow.union(absolute), area, Point { x: false, y: false }, scroll);
        let reach = |r: Rect<f32>| {
            [r.left.min(0.0), r.right.max(own.size.width), r.top.min(0.0), r.bottom.max(own.size.height)]
        };
        if propagates && self.parent(node).is_some() && reach(own.scrollable_overflow_rect.rect()) != reach(rect.rect())
        {
            return false;
        }
        self.set_scrollable_overflow(node, rect);
        true
    }
}
