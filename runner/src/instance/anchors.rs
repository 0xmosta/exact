//! Where the JavaScript runtime keeps a region's anchors among its parent's
//! children (`host/web-js/mount.js` `range`, `each`): an empty comment before
//! and after the nodes of an `if`, `match` or `for`, around each `for`
//! row that is anything but one element, and around the window of a
//! virtualized list that has fixed children (`list.js` `vl`). A document
//! written for that runtime carries them, so adopting it makes none (LLP
//! 1048.000 D6). A `head` is no element: its place is a comment too, which
//! the document writes where the head is (`mount.js` `hd`).
//!
//! An element that says `portal` (@ref LLP 1013.002 D7) is served as
//! `portal.js` places it: a placeholder comment at its declaration, before
//! which its declaration's anchors stand, and the element where it is shown,
//! after its destination's own children and anchors, or in the hidden
//! holder. A `for` row of one such element is bracketed, as the runtime's
//! anchor beside the element makes it two nodes, except in a list, whose item
//! wrapper holds both.

use super::*;
use std::collections::{HashMap, HashSet};

/// A served document's region anchors and virtualized wrapper keys.
#[derive(Debug, Default)]
pub struct Anchors {
    before: HashMap<ViewId, u32>,
    after: HashMap<ViewId, u32>,
    row_keys: HashMap<ViewId, (Value, u32)>,
    control_keys: HashMap<ViewId, Vec<(Value, u32)>>,
    keys: Vec<(Value, u32)>,
    /// Where each `portal` bearer is served, when the plan says `portal`.
    placed: Option<Box<Placed>>,
    /// While a plan that says `portal` is walked, the elements the node
    /// visited is declared in, outermost first.
    within: Vec<ViewId>,
}

/// The `portal` bearers of a served document.
#[derive(Debug, Default)]
struct Placed {
    /// Each bearer the tree realizes, with the keys of the rows around it,
    /// outermost first.
    bearers: HashMap<ViewId, Vec<(Value, u32)>>,
    /// The element each bearer, and each element a bearer is declared in, is
    /// declared in.
    up: HashMap<ViewId, ViewId>,
    /// The children each parent of a bearer declares, in order.
    declared: HashMap<ViewId, Vec<ViewId>>,
    /// The bearers `portal` places, in a destination (their declaration
    /// parent included) or the holder: none is served after its placeholder.
    away: HashSet<ViewId>,
    /// The hidden bearers, in declaration preorder.
    hidden: Vec<ViewId>,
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

    /// The typed key and repeat of a virtualized row wrapper.
    pub fn row_key(&self, wrapper: ViewId) -> Option<(&Value, u32)> {
        self.row_keys.get(&wrapper).map(|(key, dup)| (key, *dup))
    }

    /// The enclosing rows of a control, from outermost to innermost.
    pub fn control_keys(&self, view: ViewId) -> Option<&[(Value, u32)]> {
        self.control_keys.get(&view).map(Vec::as_slice)
    }

    /// The enclosing rows of an element that says `portal`, from outermost
    /// to innermost; `None` for any other.
    pub fn bearer(&self, view: ViewId) -> Option<&[(Value, u32)]> {
        let placed = self.placed.as_ref()?;
        placed.bearers.get(&view).map(Vec::as_slice)
    }

    /// The element a bearer, or an element a bearer is declared in, is
    /// declared in, which need not be the one it is shown in; `None` for a
    /// root and any other element.
    pub fn declared_in(&self, view: ViewId) -> Option<ViewId> {
        self.placed.as_ref()?.up.get(&view).copied()
    }

    /// The children `parent` declares, where one of them says `portal`: a
    /// bearer among them shown elsewhere leaves only its placeholder here.
    pub fn declared(&self, parent: ViewId) -> Option<&[ViewId]> {
        let placed = self.placed.as_ref()?;
        placed.declared.get(&parent).map(Vec::as_slice)
    }

    /// Whether `portal` places a bearer, in a destination or the holder,
    /// rather than leaving it after its placeholder.
    pub fn away(&self, view: ViewId) -> bool {
        self.placed.as_ref().is_some_and(|p| p.away.contains(&view))
    }

    /// The hidden bearers, in declaration preorder: the holder's content.
    pub fn hidden(&self) -> &[ViewId] {
        self.placed.as_ref().map_or(&[], |p| p.hidden.as_slice())
    }

    fn bears(&self, plan: &Plan, n: &NodeInst) -> bool {
        self.placed.is_some() && portal::bears(plan, n.node)
    }

    /// One parent's `children` after `pending` anchors no view has followed
    /// yet; those the next view, or the parent's end, takes. `wrapped`: the
    /// parent is a list that holds each child in an item wrapper, which a
    /// bearer's placeholder is in too.
    fn list(&mut self, plan: &Plan, children: &[Child], mut pending: u32, wrapped: bool) -> u32 {
        let head = |n: &NodeInst| plan.node(n.node).node_type == NodeType::Head as u8;
        for child in children {
            match child {
                Child::Node(n) => {
                    if pending > 0 {
                        self.before.insert(n.view, pending);
                        pending = 0;
                    }
                    self.node(plan, n);
                }
                Child::Region(r) => {
                    pending += 1;
                    match &r.active {
                        Active::Arm { roots, .. } => {
                            pending = self.list(plan, roots, pending, wrapped);
                        }
                        Active::Rows { rows } => {
                            for row in rows {
                                let element = matches!(&row.roots[..],
                                    [Child::Node(n)] if !head(n) && (wrapped || !self.bears(plan, n)));
                                let bracket = u32::from(!element);
                                self.keys.push((row.key.clone(), row.dup));
                                pending = self.list(plan, &row.roots, pending + bracket, wrapped)
                                    + bracket;
                                self.keys.pop();
                            }
                        }
                    }
                    pending += 1;
                }
            }
        }
        pending
    }

    fn node(&mut self, plan: &Plan, n: &NodeInst) {
        if !self.keys.is_empty() && crate::rows::replay_control(plan, &plan.node(n.node)) {
            self.control_keys.insert(n.view, self.keys.clone());
        }
        if self.bears(plan, n) {
            let placed = self
                .placed
                .as_mut()
                .expect("a bearer is only found where the plan places");
            placed.bearers.insert(n.view, self.keys.clone());
            // Its declaration path, up to where an earlier bearer's joins it.
            let mut child = n.view;
            for &parent in self.within.iter().rev() {
                let joined = placed.up.insert(child, parent);
                debug_assert!(joined.is_none_or(|p| p == parent), "view {child}");
                if joined.is_some() {
                    break;
                }
                child = parent;
            }
        }
        let walked = self.placed.is_some();
        if walked {
            self.within.push(n.view);
        }
        self.children(plan, n);
        if walked {
            self.within.pop();
        }
    }

    /// The anchors in and below `n`.
    fn children(&mut self, plan: &Plan, n: &NodeInst) {
        let Some(list) = n.list() else {
            let wrapped = plan.node(n.node).node_type == NodeType::List as u8;
            let pending = self.list(plan, &n.children, 0, wrapped);
            if let Some(placed) = self.placed.as_mut() {
                let declared = roots_of(&n.children);
                if declared.iter().any(|c| placed.bearers.contains_key(c)) {
                    placed.declared.insert(n.view, declared);
                }
            }
            if pending > 0 {
                self.after.insert(n.view, pending);
            }
            return;
        };
        // A virtualized list's children are its fixed ones, before and after a window of spacers and row
        // wrappers. A mounted row is one element in its wrapper. With fixed children the list keeps an anchor
        // at each end of the window (list.js `vl`).
        list.visit_rows(&mut |_, wrapper, row| {
            self.row_keys.insert(wrapper, (row.key.clone(), row.dup));
            self.keys.push((row.key.clone(), row.dup));
            self.below(plan, &row.roots);
            self.keys.pop();
        });
        let fixed = list.fixed_split();
        let (lead, trail) = n.children.split_at(fixed.unwrap_or(0));
        let end = u32::from(fixed.is_some());
        let mut pending = self.list(plan, lead, 0, false) + end;
        if let Some(first) = list.window_first().filter(|_| pending > 0) {
            self.before.insert(first, pending);
            pending = 0;
        }
        pending = self.list(plan, trail, pending + end, false);
        if pending > 0 {
            self.after.insert(n.view, pending);
        }
    }

    /// The nodes among `children`, whose own children have anchors.
    fn below(&mut self, plan: &Plan, children: &[Child]) {
        for child in children {
            match child {
                Child::Node(n) => self.node(plan, n),
                Child::Region(r) => match &r.active {
                    Active::Arm { roots, .. } => self.below(plan, roots),
                    Active::Rows { rows } => {
                        for row in rows {
                            self.keys.push((row.key.clone(), row.dup));
                            self.below(plan, &row.roots);
                            self.keys.pop();
                        }
                    }
                },
            }
        }
    }
}

impl Tree {
    /// The region anchors of the document this tree projects. A view's root is a node (LLP 1010 §1), so the
    /// document's own roots have none.
    pub(crate) fn anchors(&self, plan: &Plan) -> Anchors {
        let mut out = Anchors {
            placed: self.portals.is_some().then(Box::default),
            ..Anchors::default()
        };
        out.below(plan, &self.children);
        debug_assert!(out.within.is_empty());
        if let Some(placed) = out.placed.as_mut() {
            let mut hidden = Vec::new();
            for (mover, rank, shown_nowhere) in self.placed_movers() {
                debug_assert!(placed.bearers.contains_key(&mover), "view {mover}");
                placed.away.insert(mover);
                if shown_nowhere {
                    hidden.push((rank, mover));
                }
            }
            // Placement's preorder, which takes a virtualized list's fixed
            // children before its rows, as its document holds them.
            hidden.sort_unstable();
            placed.hidden = hidden.into_iter().map(|(_, mover)| mover).collect();
        }
        out
    }
}
