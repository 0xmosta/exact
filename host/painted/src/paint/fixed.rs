//! `position: fixed` paint and clip-escape tracking (LLP 1083.001 D4).
use super::*;
use exact_kernel::FixedContainingBlock;

/// One deferred `position: fixed` node escaping an intermediate overflow clip.
pub(super) struct Deferred {
    pub(super) id: ViewId,
    pub(super) dark: bool,
    pub(super) reveal: Option<ViewId>,
    pub(super) rank: i64,
    pub(super) discard_players: bool,
}

/// Active containing-block paint frame on the walk stack.
pub(super) struct Frame {
    pub(super) cb: FixedContainingBlock,
    pub(super) ts: Transform,
    pub(super) offset: PaintOffset,
    pub(super) clip: Option<Rect4>,
    pub(super) hit_space: Option<(Transform, Option<Rect4>)>,
    pub(super) field_clip: grid::FieldClip,
    pub(super) clips_pushed: u32,
    pub(super) deferred: Vec<Deferred>,
}

/// Per-walk state for `position: fixed` containing blocks.
#[derive(Default)]
pub(super) struct FixedWalk {
    stack: Vec<Frame>,
    /// Set while painting a resolved or deferred `position: fixed` node so it does not re-defer.
    painting: Option<ViewId>,
}

/// How a `position: fixed` node should be painted relative to its containing block.
pub(super) enum FixedTarget {
    /// Containing block is not on this walk's stack (e.g., offscreen subtree walk).
    Missing,
    /// No intermediate overflow clip: paint immediately with the CB's state.
    InPlace(
        Transform,
        PaintOffset,
        Option<Rect4>,
        Option<(Transform, Option<Rect4>)>,
        grid::FieldClip,
    ),
    /// An intermediate overflow clip lies between CB and node: deferred to CB flush.
    Deferred,
}

impl FixedWalk {
    /// Begin the viewport fixed-containing-block scope for a frame.
    pub(super) fn push_viewport(&mut self) {
        self.push(
            FixedContainingBlock::Viewport,
            Transform::identity(),
            (0.0, 0.0),
            None,
            None,
            None,
        );
    }

    /// Push a host-block containing block if `node` owns a `HostBlock` and is not a CSS fixed CB.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_block(
        &mut self,
        kernel: &Kernel,
        node: &NodeRef<'_>,
        ts: Transform,
        offset: PaintOffset,
        clip: Option<Rect4>,
        hit_space: Option<(Transform, Option<Rect4>)>,
        field_clip: grid::FieldClip,
    ) -> bool {
        if kernel.host_block(node.id).is_some() && !node.is_fixed_containing_block() {
            self.push(
                FixedContainingBlock::Block(node.id),
                ts,
                offset,
                clip,
                hit_space,
                field_clip,
            );
            true
        } else {
            false
        }
    }

    /// Push clip/CB tracking before painting `node`'s children.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn enter_children(
        &mut self,
        node: &NodeRef<'_>,
        clips: bool,
        ts: Transform,
        child_offset: PaintOffset,
        child_rect: Option<Rect4>,
        hit_space: Option<(Transform, Option<Rect4>)>,
        field_clip: grid::FieldClip,
    ) -> bool {
        if clips {
            self.push_clip();
        }
        if node.is_fixed_containing_block() {
            self.push(
                FixedContainingBlock::Ancestor(node.id),
                ts,
                child_offset,
                child_rect,
                hit_space,
                field_clip,
            );
            true
        } else {
            false
        }
    }

    pub(super) fn push(
        &mut self,
        cb: FixedContainingBlock,
        ts: Transform,
        offset: PaintOffset,
        clip: Option<Rect4>,
        hit_space: Option<(Transform, Option<Rect4>)>,
        field_clip: grid::FieldClip,
    ) {
        self.stack.push(Frame {
            cb,
            ts,
            offset,
            clip,
            hit_space,
            field_clip,
            clips_pushed: 0,
            deferred: Vec::new(),
        });
    }

    pub(super) fn pop(&mut self) -> Option<Frame> {
        self.stack.pop()
    }

    pub(super) fn is_painting(&self, id: ViewId) -> bool {
        self.painting == Some(id)
    }

    pub(super) fn replace_painting(&mut self, next: Option<ViewId>) -> Option<ViewId> {
        std::mem::replace(&mut self.painting, next)
    }

    /// Whether `id` waits in a frame's queue for its flush.
    pub(super) fn has_deferred(&self, id: ViewId) -> bool {
        self.stack
            .iter()
            .any(|frame| frame.deferred.iter().any(|node| node.id == id))
    }

    pub(super) fn push_clip(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.clips_pushed += 1;
        }
    }

    pub(super) fn pop_clip(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.clips_pushed = top.clips_pushed.saturating_sub(1);
        }
    }

    /// Resolve how to paint a `position: fixed` node `id` with containing block `cb`.
    pub(super) fn enter(
        &mut self,
        id: ViewId,
        cb: FixedContainingBlock,
        dark: bool,
        reveal: Option<ViewId>,
        rank: i64,
        discard_players: bool,
    ) -> FixedTarget {
        let Some(idx) = self.stack.iter().rposition(|f| f.cb == cb) else {
            return FixedTarget::Missing;
        };
        let is_top = idx + 1 == self.stack.len();
        let frame = &mut self.stack[idx];
        if is_top && frame.clips_pushed == 0 {
            FixedTarget::InPlace(
                frame.ts,
                frame.offset,
                frame.clip,
                frame.hit_space,
                frame.field_clip,
            )
        } else {
            frame.deferred.push(Deferred {
                id,
                dark,
                reveal,
                rank,
                discard_players,
            });
            FixedTarget::Deferred
        }
    }
}

impl Painter {
    /// Intercept a `position: fixed` node before painting it. Returns `true` if the node was
    /// handled (painted in place with its CB's state, or deferred past intermediate clips).
    pub(super) fn paint_fixed_enter(
        &mut self,
        walk: &mut Walk<'_, '_>,
        node: &NodeRef<'_>,
    ) -> bool {
        if walk.fixed.painting == Some(node.id)
            || node.layout_position() != exact_kernel::PositionType::Fixed
        {
            return false;
        }
        let Some(cb) = node.fixed_containing_block() else {
            return false;
        };
        let rank = walk.ranks.get(&node.id).copied().unwrap_or(0);
        match walk.fixed.enter(
            node.id,
            cb,
            self.dark,
            walk.reveal,
            rank,
            walk.discard_players,
        ) {
            FixedTarget::Missing => false,
            FixedTarget::InPlace(ts, offset, clip, hit_space, field_clip) => {
                self.row_refuse();
                self.damage.unsupported = true;
                let prev_painting = walk.fixed.painting.replace(node.id);
                let prev_hit = std::mem::replace(&mut walk.hit_space, hit_space);
                let prev_field_clip = std::mem::replace(&mut walk.field_clip, field_clip);
                self.node_content(walk, node.id, ts, offset, clip);
                walk.field_clip = prev_field_clip;
                walk.hit_space = prev_hit;
                walk.fixed.painting = prev_painting;
                true
            }
            FixedTarget::Deferred => {
                self.row_refuse();
                self.damage.unsupported = true;
                true
            }
        }
    }

    /// Pop the top containing-block frame and paint any `position: fixed` boxes deferred to it,
    /// sorted by CSS stacking rank.
    pub(super) fn flush_fixed(&mut self, walk: &mut Walk<'_, '_>) {
        let Some(mut frame) = walk.fixed.pop() else {
            return;
        };
        if frame.deferred.is_empty() {
            return;
        }
        frame.deferred.sort_by_key(|d| d.rank);
        let prev_dark = self.dark;
        let prev_reveal = walk.reveal;
        let prev_hit = walk.hit_space;
        let prev_field_clip = walk.field_clip;
        for item in frame.deferred {
            self.dark = item.dark;
            walk.reveal = item.reveal;
            walk.hit_space = frame.hit_space;
            walk.field_clip = frame.field_clip;
            let prev_painting = walk.fixed.painting.replace(item.id);
            self.with_discarded_players(walk, item.discard_players, |painter, walk| {
                painter.node_content(walk, item.id, frame.ts, frame.offset, frame.clip);
            });
            walk.fixed.painting = prev_painting;
        }
        self.dark = prev_dark;
        walk.reveal = prev_reveal;
        walk.hit_space = prev_hit;
        walk.field_clip = prev_field_clip;
    }
}
