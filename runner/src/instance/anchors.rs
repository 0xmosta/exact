//! Where the JavaScript runtime keeps a region's anchors among its parent's
//! children (`host/web-js/mount.js` `range`, `each`): an empty comment before
//! and after the nodes of an `if`, `match` or `for`, and around each `for`
//! row that is anything but one element. A document written for that runtime
//! carries them, so adopting it makes none (LLP 1048.000 D6).

use super::*;
use std::collections::HashMap;

/// How many anchors go before each view, and after a parent's last child.
#[derive(Debug, Default)]
pub struct Anchors {
    before: HashMap<ViewId, u32>,
    after: HashMap<ViewId, u32>,
}

impl Anchors {
    /// The anchors just before `view` among its siblings.
    pub fn before(&self, view: ViewId) -> u32 {
        self.before.get(&view).copied().unwrap_or(0)
    }

    /// The anchors after the last child of `parent`.
    pub fn after(&self, parent: ViewId) -> u32 {
        self.after.get(&parent).copied().unwrap_or(0)
    }

    /// One parent's `children` after `pending` anchors no view has followed
    /// yet; those the next view, or the parent's end, takes.
    fn list(&mut self, children: &[Child], mut pending: u32) -> u32 {
        for child in children {
            match child {
                Child::Node(n) => {
                    if pending > 0 {
                        self.before.insert(n.view, pending);
                        pending = 0;
                    }
                    self.node(n);
                }
                Child::Region(r) => {
                    pending += 1;
                    match &r.active {
                        Active::Arm { roots, .. } => pending = self.list(roots, pending),
                        Active::Rows { rows } => {
                            for row in rows {
                                let bracket =
                                    u32::from(!matches!(&row.roots[..], [Child::Node(_)]));
                                pending = self.list(&row.roots, pending + bracket) + bracket;
                            }
                        }
                    }
                    pending += 1;
                }
            }
        }
        pending
    }

    fn node(&mut self, n: &NodeInst) {
        // A virtualized list keeps its own anchors around its window (list.js), which the page's reader makes.
        if n.list().is_some() {
            return self.below(&n.children);
        }
        let pending = self.list(&n.children, 0);
        if pending > 0 {
            self.after.insert(n.view, pending);
        }
    }

    /// The nodes among `children`, whose own children have anchors.
    fn below(&mut self, children: &[Child]) {
        for child in children {
            match child {
                Child::Node(n) => self.node(n),
                Child::Region(r) => match &r.active {
                    Active::Arm { roots, .. } => self.below(roots),
                    Active::Rows { rows } => rows.iter().for_each(|row| self.below(&row.roots)),
                },
            }
        }
    }
}

impl Tree {
    /// The region anchors of the document this tree projects. A view's root is a node (LLP 1010 §1), so the
    /// document's own roots have none.
    pub(crate) fn anchors(&self) -> Anchors {
        let mut out = Anchors::default();
        out.below(&self.children);
        out
    }
}
