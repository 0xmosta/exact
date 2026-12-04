use super::{DataSource, NodesId, Runner, ViewId};
use crate::vm::Frame;
use std::collections::btree_map::Entry;

pub(in crate::runner) struct DragLeave {
    scope: (NodesId, Vec<Frame>),
    visits: usize,
}

impl<D: DataSource> Runner<D> {
    /// Retain the scope of an entered web element that declares `dragleave`.
    /// An exit animation can keep its DOM element after the runner removes it.
    pub fn begin_drag_visit(&mut self, view: ViewId) {
        if let Some(leave) = self.drag_leaves.get_mut(&view) {
            leave.visits = leave
                .visits
                .checked_add(1)
                .expect("drag visit count exhausted");
        } else if let Some(scope) = self.find(view) {
            self.drag_leaves
                .insert(view, DragLeave { scope, visits: 1 });
        }
    }

    /// End a web visit whose `dragleave` will not be dispatched.
    pub fn discard_drag_visit(&mut self, view: ViewId) {
        self.finish_drag_visit(view, false);
    }

    /// An exiting view's leave uses its last committed row arguments.
    pub(in crate::runner) fn refresh_drag_leave_scopes(&mut self) {
        let Some(tree) = &self.tree else { return };
        for (&view, leave) in &mut self.drag_leaves {
            if let Some(scope) =
                tree.find(view, |v| self.kernel.node(v).and_then(|n| n.parent), &mut 0)
            {
                leave.scope = scope;
            }
        }
    }

    pub(super) fn finish_drag_visit(
        &mut self,
        view: ViewId,
        detached: bool,
    ) -> Option<(NodesId, Vec<Frame>)> {
        let Entry::Occupied(mut entry) = self.drag_leaves.entry(view) else {
            return None;
        };
        let leave = entry.get_mut();
        debug_assert!(leave.visits > 0);
        leave.visits -= 1;
        if leave.visits == 0 {
            let leave = entry.remove();
            return detached.then_some(leave.scope);
        }
        detached.then(|| leave.scope.clone())
    }
}
