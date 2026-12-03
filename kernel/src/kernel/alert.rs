//! Host-owned alert titles, and the popovers open as choosers.
//!
//! Neutral's title is CSS generated content: it participates in the alert's
//! flex layout and scrolling, but is no authored node, wire id or accessibility
//! node. The arena keeps only its presence; layout derives text and metrics
//! from the owning dialog on every refresh.

use super::Kernel;
use crate::error::{KernelError, LayoutError};
use crate::id::{Frame, NodeKey, ViewId};
use crate::layout::LayoutMirror;

impl crate::NodeRef<'_> {
    /// The generated Neutral alert title's style, shared by layout and paint.
    pub fn alert_title_style(&self) -> crate::StyleProps {
        self.arena.alert_title_style(self.slot)
    }
}

impl Kernel {
    /// Whether `view` is a closed `dialog`: one no host presents or measures,
    /// which has no layout box, as the web's closed `dialog` is `display:
    /// none`. Nothing inside it is laid out until it opens.
    pub fn is_closed_dialog(&self, view: ViewId) -> bool {
        self.arena
            .slot_of(view)
            .is_some_and(|slot| super::block::closed_dialog(&self.arena, slot))
    }

    /// Request the viewport as a dialog's containing block. A sheet's own
    /// block takes precedence. With neither block a dialog has no layout box.
    pub fn measure_dialog(&mut self, view: ViewId, measure: bool) -> bool {
        let Some(slot) = self.arena.slot_of(view) else {
            return false;
        };
        let changed = if measure
            && self.arena.props(slot).str(crate::PropId::SemanticTag) == Some("dialog")
        {
            self.arena.alert_state.measured_dialogs.insert(slot)
        } else {
            self.arena.alert_state.measured_dialogs.remove(slot)
        };
        // A root takes no implied block, so it is styled again here
        if changed && self.arena.is_root(slot) {
            self.restyle_block(slot);
        }
        changed
    }

    /// The top-layer boxes the host shows now, in place of those it last
    /// named. A popover not among them has no box on the screen: it is
    /// closed, which the web lays out as `display: none`, or its host shows
    /// it as the platform's own menu. A host may keep a closed one's layout
    /// box, so what asks whether a popover has a box reads this
    /// ([`crate::NodeRef::list_markers`]).
    pub fn set_shown_top_layer(&mut self, boxes: impl IntoIterator<Item = NodeKey>) {
        self.arena.alert_state.shown.clear();
        for key in boxes {
            if let Some(slot) = self.arena.resolve(key) {
                self.arena.alert_state.shown.insert(slot);
            }
        }
    }

    /// Call as a popover opens, with whether its source has a layout box (the
    /// web's `checkVisibility()`), and with `false` as it closes. An opening
    /// popover of a chooser's shape is a chooser until it closes, whatever
    /// its content becomes meanwhile, as the web marks `data-exact-chooser`
    /// only in `beforetoggle`.
    pub fn set_popover_source_visible(
        &mut self,
        view: ViewId,
        visible: bool,
    ) -> Result<(), KernelError> {
        let slot = self
            .arena
            .slot_of(view)
            .ok_or(LayoutError::UnknownView(view))?;
        let changed = if visible && self.arena.chooser_shape(slot) {
            self.arena.alert_state.choosers.insert(slot)
        } else {
            self.arena.alert_state.choosers.remove(slot)
        };
        if changed {
            self.intrinsic_changed(slot);
        }
        Ok(())
    }

    /// Set whether `view` has the host-rendered alert title item. Reasserting
    /// presence refreshes its measurement after label or inherited-text edits.
    pub fn set_alert_prefix(&mut self, view: ViewId, present: bool) -> Result<(), KernelError> {
        let slot = self
            .arena
            .slot_of(view)
            .ok_or(LayoutError::UnknownView(view))?;
        self.arena.set_alert_prefix(slot, present);
        if let (Some(owner), Some(tree)) = (
            self.arena.taffy(slot),
            self.layout.as_deref_mut().and_then(LayoutMirror::tree),
        ) {
            tree.sync_alert_prefix(&self.arena, slot, owner);
        }
        Ok(())
    }

    /// The generated title item's live layout frame in the dialog block.
    pub fn alert_prefix_frame(&self, view: ViewId) -> Option<Frame> {
        let slot = self.arena.slot_of(view)?;
        self.layout
            .as_deref()
            .and_then(LayoutMirror::tree_ref)?
            .alert_prefix_frame(&self.arena, slot)
    }
}
