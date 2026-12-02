//! A list item's marker: the label its list gives it
//! ([`NodeRef::list_markers`]), drawn in the cells outside the item.

use super::{clusters, faded, is_layer, rgb, snap, Scene};
use crate::grid::{CellRect, Grid, Style};
use exact_kernel::style::cells::ROW;
use exact_kernel::{Direction, Display, FontStyle, NodeRef, NodeType, PropId, StyleId, ViewId};
use std::collections::HashMap;

/// Each list's labels by item, read once in a paint that shows one of them.
/// An item painted apart from its list (a viewport-fixed box, an open layer)
/// finds its label here.
#[derive(Default)]
pub(super) struct Markers(HashMap<ViewId, HashMap<ViewId, String>>);

impl Markers {
    /// `item`'s label beside its `rect`, on its first line, in the item's
    /// colour, weight and slant. `clip` is the one the item's box paints
    /// under: its own `overflow` does not clip a marker outside it. A label
    /// wider than the list's indent keeps its place and loses the cells
    /// outside `clip`.
    pub(super) fn draw(
        &mut self,
        scene: &Scene<'_>,
        grid: &mut Grid,
        item: &NodeRef<'_>,
        rect: CellRect,
        clip: CellRect,
        dy: f32,
    ) {
        if item.props.str(PropId::SemanticTag) != Some("li") {
            return;
        }
        // The first line is the first child the walk paints in flow.
        let y = item
            .child_nodes()
            .find(|child| {
                child.style.display != Display::None
                    && !child.layout_position().is_out_of_flow()
                    && !is_layer(child)
                    && child.node_type != NodeType::Head
            })
            .map_or(rect.y, |child| snap(child.frame.y - dy, ROW));
        if y < clip.y || y >= clip.y + clip.h {
            return;
        }
        let Some(list) = item.parent.and_then(|id| scene.kernel.node(id)) else {
            return;
        };
        let labels = self.0.entry(list.id).or_insert_with(|| {
            list.list_markers()
                .into_iter()
                .flatten()
                .filter_map(|(item, label)| Some((item.id, label?)))
                .collect()
        });
        let Some(label) = labels.get(&item.id) else {
            return;
        };
        let label = clusters(label);
        let rtl = item.computed_row(StyleId::Direction, |s| s.direction) == Direction::Rtl;
        // One cell apart: the space a marker's text ends with (CSS Counter
        // Styles 3, the `suffix` descriptor: `". "` after a number).
        let mut x = if rtl {
            rect.x + rect.w + 1
        } else {
            rect.x - 1 - label.iter().map(|(_, cols)| *cols as i32).sum::<i32>()
        };
        let weight = item.computed_row(StyleId::FontWeight, |s| s.font_weight);
        let style = Style {
            fg: rgb(item.text_color().resolve(scene.dark)),
            bold: weight >= 600,
            italic: item.computed_row(StyleId::FontStyle, |s| s.font_style) != FontStyle::Normal,
            faint: weight <= 300 || faded(scene.kernel, item.id),
            ..Style::default()
        };
        for (text, cols) in label.iter().filter(|(_, cols)| *cols > 0) {
            grid.put(x, y, text, *cols, style, clip);
            x += *cols as i32;
        }
    }
}
