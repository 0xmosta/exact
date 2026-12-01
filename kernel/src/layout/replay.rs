//! The boundaries a layout's changes stay inside (`prepare_boundaries`), replayed deepest first.
use super::*;

/// Replay each boundary from its saved input. Where a replay's parent-facing
/// output changed, its parent is marked and the root pass lays it out. A
/// boundary no other change reached (`placing`, `resizing`) keeps its flow's
/// layout: only what it holds absolutely, or its `resized` items' cross
/// sizes, changed (`place_with_measure`). Returns the replays that held.
pub(super) fn replay<F>(
    taffy: &mut TaffyTree<MeasureContext>,
    baselines_unread: &IdSet<NodeId>,
    changes: &mut absolute::Changes,
    boundaries: Vec<(NodeId, LayoutInput, taffy::tree::LayoutOutput)>,
    measure: &mut F,
) -> Result<usize, LayoutError>
where
    F: FnMut(
        LayoutInput,
        NodeId,
        Option<&mut MeasureContext>,
        &taffy::Style,
    ) -> taffy::tree::LayoutOutput,
{
    let (mut held, mut kept) = (0, 0);
    // In debug, every box placed so in a small tree is checked, the first in
    // a large one (each check copies the tree).
    #[cfg(debug_assertions)]
    let (mut check, small) = (true, taffy.total_node_count() <= 512);
    for (node, input, previous) in boundaries {
        let (placing, resizing, resized) = (&changes.placing, &changes.resizing, &changes.resized);
        let alone = placing.contains(&node) || resizing.contains(&node);
        let placed = (alone && !taffy.dirty(node).unwrap_or(true))
            .then(|| {
                let resized = |c| resizing.contains(&node) && resized.contains(&c);
                taffy.place_with_measure(node, input, previous, resized, &mut *measure)
            })
            .flatten();
        // In debug, the general way: the box laid out whole, as it now holds.
        #[cfg(debug_assertions)]
        if let Some(placed) = placed.filter(|_| std::mem::take(&mut check) || small) {
            let mut general = taffy.clone();
            general.mark_dirty_to(node, node);
            let whole = general.compute_boundary_with_measure(node, input, &mut *measure);
            assert_eq!(placed, whole, "a box laid out whole agrees");
            // A hidden child's order is whatever its cache last kept.
            let shown = |c: &NodeId| {
                taffy
                    .style(*c)
                    .is_ok_and(|s| s.display != taffy::Display::None)
            };
            for child in taffy.child_ids(node).filter(shown) {
                assert_eq!(
                    taffy.unrounded_layout(child),
                    general.unrounded_layout(child),
                    "its children are where its layout puts them"
                );
            }
        }
        let mut output = match placed {
            Some(output) => output,
            None => {
                if alone {
                    taffy.mark_dirty_to(node, node);
                }
                taffy.compute_boundary_with_measure(node, input, &mut *measure)
            }
        };
        // Both axes clip here; the changed internal extent is published on
        // this box but cannot contribute to an ancestor's scrollable extent.
        // A containing block that does not clip (`absolute.rs`) contributes
        // only where its overflow passes its border box.
        let border = taffy.unrounded_layout(node).border;
        if taffy.style(node).is_ok_and(boundary_style)
            || absolute::same_reach(&output, &previous, border)
        {
            output.scrollable_overflow_rect = previous.scrollable_overflow_rect;
        }
        if baselines_unread.contains(&node) {
            output.baselines = previous.baselines;
        }
        if output != previous {
            if let Some(parent) = taffy.parent(node) {
                taffy
                    .mark_dirty(parent)
                    .map_err(|e| LayoutError::Engine(format!("boundary: {e:?}")))?;
            }
        } else {
            held += 1;
            kept += usize::from(placed.is_some());
        }
    }
    #[cfg(test)]
    {
        changes.placed_alone = kept;
    }
    #[cfg(not(test))]
    let _ = kept;
    changes.resized.clear();
    changes.resizing.clear();
    Ok(held)
}
