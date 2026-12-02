//! @ref LLP 1123 D2 — where a host shows a block: in a native container of its own, or in the
//! document's own surface where its root lies, as a host that draws one canvas shows it.
use super::Kernel;
use crate::error::{KernelError, LayoutError};
use crate::id::ViewId;
use crate::NodeFlags;

/// Where a host shows a block (LLP 1123 D2): in a native container of its own, so its subtree's
/// frames are in the block's space, or in the document's own surface where its root lies in its
/// parent, as a host that draws one canvas shows it (the painted hosts), so its frames are in its
/// parent's space, the block at the parent's border box. Every owner-space quantity, the band, the
/// observations, the keyboard and the geometry facts' owner space, stays the block's either way
/// (`area::band_at`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockSpace {
    /// In a native container of its own: the native hosts' blocks.
    #[default]
    Own,
    /// In the document's surface, at its parent's border box.
    Document,
}

impl Kernel {
    /// Show `view`'s block in `space` ([`BlockSpace`]): in the document's surface its subtree's
    /// frames are published in its parent's space, at the parent's border box, and in a container
    /// of its own in the block's. Refuses a view with no block. Returns whether it changed, which
    /// owes a layout.
    pub fn set_block_space(
        &mut self,
        view: ViewId,
        space: BlockSpace,
    ) -> Result<bool, KernelError> {
        let slot = self
            .arena
            .slot_of(view)
            .ok_or(LayoutError::UnknownView(view))?;
        let held = (self.arena.blocks.held_mut(slot)).ok_or(LayoutError::HostBlock(
            "a block's space is that of a box with a block: give it one first (`set_host_block`)",
        ))?;
        if std::mem::replace(&mut held.space, space) == space {
            return Ok(false);
        }
        self.arena.observations.moved(slot);
        // Its subtree is published again where the block now lies
        self.arena.flags_mut(slot).insert(NodeFlags::ATTACHED);
        if let (Some(node), Some(layout)) = (self.arena.taffy(slot), self.layout.as_deref_mut()) {
            layout.mark_dirty(node);
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "block_space_tests.rs"]
mod tests;
