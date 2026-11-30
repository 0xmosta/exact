//! Which containing block holds each out-of-flow box that is not its parent's
//! (LLP 1074 T1, LLP 1083.001 D3).
use super::{LayoutTree, MeasureContext};
use crate::id::IdMap;
use taffy::{NodeId, TaffyTree};

impl LayoutTree {
    // @ref LLP 1074 T1; LLP 1083.001 D3 — an `absolute` box's containing block
    // is its nearest ancestor that is not `static`, or the top of its tree. A
    // `fixed` box's containing block is its nearest `fixed_cb` ancestor, or the
    // viewport at the root of its tree (`set_hoisted_fixed`).
    pub(super) fn refresh_hoists(&mut self) {
        if !std::mem::take(&mut self.hoists_stale) {
            return;
        }
        let is_static = |taffy: &TaffyTree<MeasureContext>, node| {
            taffy
                .style(node)
                .is_ok_and(|s| s.position == taffy::Position::Static)
        };
        let is_fixed_cb = |taffy: &TaffyTree<MeasureContext>, node| {
            taffy.style(node).is_ok_and(|s| s.rare.fixed_cb)
        };
        let mut owners: IdMap<NodeId, Vec<NodeId>> = IdMap::default();
        let mut fixed_owners: IdMap<NodeId, Vec<NodeId>> = IdMap::default();
        let mut absolutes: Vec<NodeId> = self.absolutes.iter().copied().collect();
        absolutes.sort_unstable_by_key(|node| u64::from(*node));
        std::mem::swap(&mut self.hoist_paths, &mut self.hoist_paths_prior);
        self.hoist_paths.clear();
        for node in absolutes {
            let Some(parent) = self.taffy.parent(node) else {
                continue;
            };
            let Ok(style) = self.taffy.style(node) else {
                continue;
            };
            // A bar is its parent's, which places it in its slot (LLP 1123 D12)
            if style.rare.bar.is_some() {
                continue;
            }
            if style.position == taffy::Position::Fixed {
                if is_fixed_cb(&self.taffy, parent) {
                    continue; // Its parent is a CSS fixed containing block.
                }
                let mut owner = parent;
                let mut hit_cb = false;
                while let Some(above) = self.taffy.parent(owner) {
                    self.hoist_paths.insert(owner);
                    owner = above;
                    if is_fixed_cb(&self.taffy, owner) {
                        hit_cb = true;
                        break;
                    }
                }
                if hit_cb {
                    owners.entry(owner).or_default().push(node);
                } else {
                    fixed_owners.entry(owner).or_default().push(node);
                }
                continue;
            }
            if !is_static(&self.taffy, parent) {
                continue; // Its parent contains it.
            }
            let mut owner = parent;
            while let Some(above) = self.taffy.parent(owner) {
                self.hoist_paths.insert(owner);
                owner = above;
                if !is_static(&self.taffy, owner) {
                    break;
                }
            }
            owners.entry(owner).or_default().push(node);
        }
        self.taffy.set_hoisted_absolutes(owners);
        self.taffy.set_hoisted_fixed(fixed_owners);
    }
}
