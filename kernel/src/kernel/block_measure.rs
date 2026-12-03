//! `Kernel::measure_block`: the size a block root would take in another block, laid out in a copy.

use super::*;
use crate::{HostCover, OwnerUpdate};

impl Kernel {
    /// The used size `view`'s subtree would have in `block`, had its host
    /// given that block instead of the one it holds: what `host_block_size`
    /// would read after `set_host_block` and a layout, with the margins that
    /// layout resolved (a percentage is of the content root). A host weighing
    /// several blocks for one box (a popover's position-area options, each
    /// its own region) measures each, then gives the one it chose.
    ///
    /// The subtree is laid out as its block's root is, by the same path
    /// (`layout::compute`: the engine, flow and fragment settling, fitting,
    /// publication, then the solve of the observations read under it), in a
    /// copy of the arena and engine tree that is dropped after: no block,
    /// frame, observation or engine record the kernel holds changes,
    /// and the next layout does what it would have done. Only the text
    /// measurer, whose answers are a pure function of their inputs, may
    /// remember what it was asked. `view` must hold a block (its host's, or
    /// a top-layer box's viewport); zero where that layout would hide it,
    /// as `host_block_size` reads then.
    pub fn measure_block(
        &mut self,
        view: ViewId,
        block: HostBlock,
    ) -> Result<BlockMeasure, KernelError> {
        self.measure_in(view, block, None)
    }

    /// [`Kernel::measure_block`] for the owner `view` would root in `block`, with what its host
    /// would change with that block (LLP 1123 D9, "Moving edges"): `update`, the owner update it
    /// would send, which the copy takes whole as [`Kernel::update_owner`] takes it, and `covers`,
    /// the covers it would set or clear ([`Kernel::set_host_cover`]). A host deciding whether to
    /// show an owner in an allocation weighs it so, and then gives the block, the covers and the
    /// update together: until then the owner keeps every field, its largest band and its readers'
    /// inputs, and the geometry facts never read the copy (D6). `view` may hold no block yet, as a
    /// route the host has not made an owner. Refuses what [`Kernel::check_owner_update`] refuses.
    pub fn measure_owner(
        &mut self,
        view: ViewId,
        block: HostBlock,
        update: OwnerUpdate,
        covers: &[(ViewId, Option<HostCover>)],
    ) -> Result<BlockMeasure, KernelError> {
        self.check_owner_update(view, &update)?;
        self.measure_in(view, block, Some((update, covers)))
    }

    /// [`Kernel::measure_block`], with a candidate owner update and covers applied in the copy.
    fn measure_in(
        &mut self,
        view: ViewId,
        block: HostBlock,
        candidate: Option<(OwnerUpdate, &[(ViewId, Option<HostCover>)])>,
    ) -> Result<BlockMeasure, KernelError> {
        let slot = self
            .arena
            .slot_of(view)
            .ok_or(LayoutError::UnknownView(view))?;
        let lengths = [block.width.length(), block.height.length()];
        if !lengths.iter().all(|l| l.is_finite() && *l >= 0.0) {
            return Err(LayoutError::InvalidOffer.into());
        }
        // An owner is weighed from no block too: its first is the copy's
        if candidate.is_none() && !self.arena.blocks.holds(slot) {
            return Err(
                LayoutError::HostBlock("only a block's root is measured in a block").into(),
            );
        }
        let tree = self.layout.as_deref().and_then(LayoutMirror::tree_ref);
        let (Some(node), Some(tree)) = (self.arena.taffy(slot), tree) else {
            return Err(LayoutError::HostBlock("not laid out yet").into());
        };
        // What only the kernel's next layout prepares, before it lays out,
        // is not a trial's to do: a block to imply or restyle (one whose
        // band moved its content root), a reader to measure (one whose band
        // changed), a symbol to size; nor is a change under the root since
        // the last layout (a text edit), which a measurer holding what that
        // layout showed would take as the text it shows. Until that layout
        // the host places by the last one.
        let (wants, moved) = self.implied_changes();
        let clear = clearance(&self.arena, slot);
        let restyle = (self.arena.blocks.held(slot)).is_some_and(|b| b.cleared != clear)
            || Blocks::slots_moved(&self.arena, slot);
        if restyle
            || !self.readers_measured(slot)
            || !wants.is_empty()
            || !moved.is_empty()
            || self.symbols_pending()
            || tree.is_dirty(node)
        {
            return Err(LayoutError::HostBlock("a layout is due first").into());
        }
        let placing = self.arena.blocks.given(slot).is_none();
        // A candidate's block is refused where its host's would be, before the copy, which holds no content region
        if candidate.is_some() {
            self.check_host_block(slot, block)?;
        }
        let (mut arena, mut trial) = (self.arena.trial_copy(), tree.clone());
        if candidate.is_none() {
            arena.blocks.set(slot, Some(block));
            trial.restyle(&arena, slot, node);
            trial.mark_dirty(node);
        }
        // Lay the copies out in place of the kernel's own, so that the
        // readers under the root solve as a layout solves them (LLP 1123
        // D9), and with no content region, whose accepted content a
        // reader's restyle would invalidate
        let kept = (
            std::mem::replace(&mut self.arena, arena),
            self.layout.replace(Box::new(trial)),
            self.region.take(),
        );
        // A candidate's block is given in the copy as its host gives it (`set_host_block`), the
        // readers a holder it changes moves measured again
        let given = match &candidate {
            Some(_) => self.set_host_block(view, Some(block)),
            None => Ok(()),
        };
        // Derive in the copies what giving the block derives below a box the trial starts
        // placing: the readers of native targets and owner segments where it becomes an owner,
        // else those of owner segments alone
        if placing && given.is_ok() {
            match owns(&self.arena, slot) {
                true => self.targets_moved(slot),
                false => self.segments_moved(slot),
            }
        }
        let measured = match candidate {
            Some((update, covers)) => given
                .and_then(|_| {
                    (covers.iter()).try_for_each(|(id, cover)| self.set_host_cover(*id, *cover))
                })
                .and_then(|_| self.apply_owner_update(view, update))
                .and_then(|_| self.measure_trial(slot, node, block)),
            None => self.measure_trial(slot, node, block),
        };
        let trial = std::mem::replace(&mut self.arena, kept.0);
        (self.layout, self.region) = (kept.1, kept.2);
        // A measurer may hold what the trial measured under the text
        // revisions it gave, so no later revision may give one again
        self.arena.spend_text_revisions(&trial);
        measured
    }

    /// `measure_block`'s trial, on the copies in place of the kernel's own:
    /// the root `slot` laid out in `block` as a layout lays out each block,
    /// with its readers solved.
    fn measure_trial(
        &mut self,
        slot: u32,
        node: taffy::NodeId,
        block: HostBlock,
    ) -> Result<BlockMeasure, KernelError> {
        let key = self.arena.key(slot);
        // Each pass clears what the root's reservations then say, which can
        // read the observations the solve moves
        let relayout = &mut |k: &mut Kernel| -> Result<LayoutReceipt, KernelError> {
            let i = (k.arena.blocks.list.iter()).position(|b| b.slot == slot);
            let i = i.expect("the measured root holds its block");
            let clear = cleared(&k.arena, &k.arena.blocks.list[i]);
            let (_, offer) = k.clear_block(i, clear);
            let tree = engine(&mut k.layout);
            let mut receipt =
                layout::compute(&mut k.arena, tree, k.measurer.as_mut(), slot, offer)?;
            // Measure the readers again where the block's used size moved
            // while its root's frame is unchanged
            if !receipt.updated.contains(&key) {
                receipt.updated.push(key);
            }
            Ok(receipt)
        };
        let mut receipt = relayout(self)?;
        self.solve_observations(slot, relayout, &[], &mut receipt)?;
        if self.arena.flags(slot).has(NodeFlags::HIDDEN) {
            return Ok(BlockMeasure::default());
        }
        let l = engine(&mut self.layout).layout(node);
        let clear = self.arena.blocks.held(slot).map_or([0.0; 4], |b| b.cleared);
        Ok(BlockMeasure {
            used: used_in(block, clear, &l),
            origin: (clear[3] + l.location.x, clear[0] + l.location.y),
            border: (l.size.width, l.size.height),
            margin: [l.margin.top, l.margin.right, l.margin.bottom, l.margin.left],
        })
    }
}

/// What `Kernel::measure_block` answers: the used size, the border box, and
/// the margins, top, right, bottom and left, as the layout resolved them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockMeasure {
    /// The used size, as `host_block_size` reads it.
    pub used: (f32, f32),
    /// Where the border box lies in the block, from the block's top left corner.
    pub origin: (f32, f32),
    /// The border box's width and height.
    pub border: (f32, f32),
    /// The margins, top, right, bottom and left.
    pub margin: [f32; 4],
}
