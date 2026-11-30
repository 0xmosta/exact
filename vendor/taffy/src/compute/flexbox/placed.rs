//! EXACT PATCH 92: a flex container's flow kept, its absolutely positioned children placed again alone.
//!
//! No step of the flex algorithm before the absolute pass reads an absolutely positioned
//! child (CSS Flexbox §4.1: it does not participate in flex layout), so where only those
//! children changed since the container's final layout, its flow is as that layout left it.
//! What the layout would change is what its absolute pass writes, and the container's
//! scrollable overflow: the union of its flow's (each in-flow item's contribution, as
//! `calculate_flex_item` adds it, and a scroll container's end padding, as
//! `final_layout_pass` does) and the absolute pass's.
//!
//! The caller checks the result against the general layout in debug
//! (`kernel/src/layout/replay.rs`).
use super::*;
use crate::tree::RoundTree;

/// Lay out `node`'s absolutely positioned children, its flow as its final layout `previous` (under
/// `inputs`) left it; the container's new output. None for a right-to-left container.
pub(crate) fn place_children(
    tree: &mut (impl LayoutFlexboxContainer + RoundTree),
    node: NodeId,
    inputs: LayoutInput,
    previous: LayoutOutput,
) -> Option<LayoutOutput> {
    let style = tree.get_flexbox_container_style(node);
    if style.direction() == Direction::Rtl {
        return None;
    }
    let mut constants = compute_constants(
        tree,
        style,
        OwnKeywordBounds::NONE,
        inputs.known_dimensions.or(previous.size.map(Some)),
        inputs.known_dimensions_are_definite,
        inputs.parent_size,
        inputs.available_space,
        inputs.sizing_mode,
    );
    constants.container_size = previous.size;
    let client = constants.container_size
        - constants.border.sum_axes()
        - Size { width: constants.scrollbar_gutter.x, height: constants.scrollbar_gutter.y };
    let container = ScrollableOverflowContainer {
        parent_is_scroll_container: constants.is_scroll_container,
        parent_size: client,
        reversed: constants.scroll_origin_reversed(),
        padding: constants.padding,
    };
    let mut flow = Rect::ZERO;
    for order in 0..tree.child_count(node) {
        let child = tree.get_child_id(node, order);
        let style = tree.get_flexbox_child_style(child);
        // A hidden child as `compute_preliminary` lays it out.
        if style.box_generation_mode() == BoxGenerationMode::None {
            drop(style);
            tree.set_unrounded_layout(child, &Layout::with_order(order as u32));
            tree.perform_child_layout(
                child,
                Size::NONE,
                Size::NONE,
                Size::MAX_CONTENT,
                SizingMode::ContentSize,
                Line::FALSE,
            );
            continue;
        }
        if style.position().is_out_of_flow() {
            continue;
        }
        let (overflow, contain) = (style.overflow(), style.contain());
        let shift = match style.position() {
            Position::Relative => {
                let inset = style
                    .inset()
                    .zip_size(constants.node_inner_size, |p, s| p.maybe_resolve(s, |val, basis| tree.calc(val, basis)));
                resolve_relative_inset(inset, &constants)
            }
            _ => Size::ZERO,
        };
        drop(style);
        // An item's order is its index among all the children (`generate_anonymous_flex_items`).
        let mut l = tree.get_unrounded_layout(child);
        if l.order != order as u32 {
            l.order = order as u32;
            tree.set_unrounded_layout(child, &l);
        }
        let location = Point {
            x: l.location.x - constants.padding_box_inset.left,
            y: l.location.y - constants.padding_box_inset.top,
        };
        // Its margin box before its relative offset (patch 67), which a scroll container's end padding extends.
        let unoffset = Point { x: location.x - shift.width, y: location.y - shift.height };
        flow = flow.union(compute_scrollable_overflow_contribution(
            location,
            l.size,
            l.scrollable_overflow_rect.rect(),
            l.border,
            overflow,
            contain,
            &container,
            Some((unoffset, l.margin)),
        ));
    }
    if constants.is_scroll_container {
        flow =
            flow.union(Rect { left: 0.0, right: constants.padding.right, top: 0.0, bottom: constants.padding.bottom });
    }
    let absolute = perform_absolute_layout_on_absolute_children(tree, node, &constants);
    let rect = finalize_scrollable_overflow(
        flow.union(absolute),
        client,
        constants.scroll_origin_reversed(),
        constants.is_scroll_container,
    );
    Some(LayoutOutput { scrollable_overflow_rect: rect, ..previous })
}
