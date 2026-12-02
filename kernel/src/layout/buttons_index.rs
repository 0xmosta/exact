//! Compact inverse index of logical ancestor scopes for native buttons (LLP 1208.000 D1.1).
use super::*;
use crate::generated::{Appearance, Display, FlexDirection, PropId, StyleId};

/// Non-inherited ancestor facts read by button face/style derivation.
/// Inherited style rows reach buttons directly via `txn::propagate_inherited`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct AncestorFacts {
    tag: u8,
    role: u8,
    alert_part: u8,
    toolbar: bool,
    popover: bool,
    list_rows: bool,
    nav_key: bool,
    chooser: bool,
    appearance_written: bool,
    list_margins: Option<[u32; 2]>,
    display: Display,
    flex_direction: FlexDirection,
    appearance: Appearance,
}

impl AncestorFacts {
    fn of(arena: &NodeArena, slot: u32) -> Self {
        let props = arena.props(slot);
        let style = arena.style(slot);
        let tag = match props.str(PropId::SemanticTag) {
            Some("header") => 1,
            Some("popover") => 2,
            Some("dialog") => 3,
            Some("nav") => 4,
            _ => 0,
        };
        let role = match props.str(PropId::AccessibilityRole) {
            Some("menu") => 1,
            Some("tablist") => 2,
            Some("radiogroup") => 3,
            Some("alertdialog") => 4,
            _ => 0,
        };
        let alert_part = match props.str(PropId::AlertPart) {
            Some("message") => 1,
            Some("actions") => 2,
            _ => 0,
        };
        Self {
            tag,
            role,
            alert_part,
            toolbar: matches!(
                props.str(PropId::ToolbarPlacement),
                Some("bottom" | "window" | "navigation")
            ),
            popover: props.get(PropId::Popover).is_some(),
            list_rows: props.bool(PropId::ListRows) == Some(true),
            nav_key: props.get(PropId::NavigationKey).is_some(),
            chooser: arena.alert_state.choosers.contains(slot),
            appearance_written: style.written.has(StyleId::Appearance),
            list_margins: arena
                .list_margins(slot)
                .map(|[l, r]| [l.to_bits(), r.to_bits()]),
            display: style.display,
            flex_direction: style.flex_direction,
            appearance: style.appearance,
        }
    }
}

/// Inline single-member storage avoids per-row `IdSet` heap allocations in dense lists.
#[derive(Clone)]
pub(super) enum Members {
    One(NodeId),
    Many(IdSet<NodeId>),
}

impl Members {
    fn from_slice(nodes: &[NodeId]) -> Self {
        debug_assert!(!nodes.is_empty());
        if nodes.len() == 1 {
            Self::One(nodes[0])
        } else {
            let mut set = IdSet::default();
            set.extend(nodes.iter().copied());
            if set.len() == 1 {
                Self::One(*set.iter().next().unwrap())
            } else {
                Self::Many(set)
            }
        }
    }

    fn insert(&mut self, node: NodeId) {
        match self {
            Self::One(existing) if *existing == node => {}
            Self::One(existing) => {
                let mut set = IdSet::default();
                set.insert(*existing);
                set.insert(node);
                *self = Self::Many(set);
            }
            Self::Many(set) => {
                set.insert(node);
            }
        }
    }

    fn extend(&mut self, nodes: &[NodeId]) {
        for &node in nodes {
            self.insert(node);
        }
    }

    /// Remove `nodes`, returning `true` if the set became empty.
    fn remove_all(&mut self, nodes: &[NodeId]) -> bool {
        match self {
            Self::One(existing) => nodes.contains(existing),
            Self::Many(set) => {
                for node in nodes {
                    set.remove(node);
                }
                if set.is_empty() {
                    return true;
                }
                if set.len() == 1 {
                    let only = *set.iter().next().unwrap();
                    *self = Self::One(only);
                } else if set.capacity() > 2 * set.len().max(16) {
                    set.shrink_to_fit();
                }
                false
            }
        }
    }

    pub(super) fn for_each(&self, mut f: impl FnMut(NodeId)) {
        match self {
            Self::One(node) => f(*node),
            Self::Many(set) => {
                for &node in set {
                    f(node);
                }
            }
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Index(IdMap<u32, Scope>);

#[derive(Clone)]
struct Scope {
    parent: Option<u32>,
    facts: AncestorFacts,
    members: Members,
}

impl Scope {
    fn new(arena: &NodeArena, slot: u32, nodes: &[NodeId]) -> Self {
        Self {
            parent: arena.parent(slot),
            facts: AncestorFacts::of(arena, slot),
            members: Members::from_slice(nodes),
        }
    }
}

impl Index {
    #[cold]
    #[inline(never)]
    fn add_path(&mut self, mut slot: Option<u32>, nodes: &[NodeId], arena: &NodeArena) {
        if nodes.is_empty() {
            return;
        }
        while let Some(at) = slot {
            match self.0.entry(at) {
                std::collections::hash_map::Entry::Occupied(mut e) => {
                    let scope = e.get_mut();
                    scope.members.extend(nodes);
                    slot = scope.parent;
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    let scope = e.insert(Scope::new(arena, at, nodes));
                    slot = scope.parent;
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn remove_path(&mut self, mut slot: Option<u32>, nodes: &[NodeId]) {
        if nodes.is_empty() {
            return;
        }
        while let Some(at) = slot {
            let Some(scope) = self.0.get_mut(&at) else {
                break;
            };
            let empty = scope.members.remove_all(nodes);
            slot = scope.parent;
            if empty {
                self.0.remove(&at);
            }
        }
        if self.0.is_empty() {
            self.0 = IdMap::default();
        } else if self.0.capacity() > 2 * self.0.len().max(16) {
            self.0.shrink_to_fit();
        }
    }

    pub(super) fn remove(&mut self, node: NodeId, slot: u32) {
        self.remove_path(Some(slot), &[node]);
    }

    pub(super) fn insert(
        &mut self,
        node: NodeId,
        arena: &NodeArena,
        slot: u32,
        out: &mut Vec<NodeId>,
    ) {
        out.clear();
        self.reconcile_chain(arena, Some(slot), out);
        self.add_path(Some(slot), &[node], arena);
    }

    /// Reconcile any stale `scope.parent` links along `start`'s acyclic arena
    /// ancestor chain before adding edges, preventing cycles under same-batch
    /// ancestry reversals (e.g. detaching beneath a `Control` or table and
    /// reversing parent/child order before commit-end reconciliation).
    #[cold]
    #[inline(never)]
    fn reconcile_chain(&mut self, arena: &NodeArena, start: Option<u32>, out: &mut Vec<NodeId>) {
        let mut stale = Vec::new();
        let mut at = start;
        while let Some(s) = at {
            if self
                .0
                .get(&s)
                .is_some_and(|scope| scope.parent != arena.parent(s))
            {
                stale.push(s);
            }
            at = arena.parent(s);
        }
        if stale.is_empty() {
            return;
        }
        // Phase 1: detach every stale scope from its old parent in the existing
        // acyclic forest before adding any new edges.
        let mut detached = Vec::new();
        for &s in &stale {
            let Some(scope) = self.0.get_mut(&s) else {
                continue;
            };
            let old = scope.parent.take();
            detached.clear();
            scope.members.for_each(|node| detached.push(node));
            self.remove_path(old, &detached);
        }
        // Phase 2: attach surviving scopes top-down along the acyclic arena chain.
        let mut attached = Vec::new();
        for &s in stale.iter().rev() {
            let new = arena.parent(s);
            let Some(scope) = self.0.get_mut(&s) else {
                continue;
            };
            scope.parent = new;
            attached.clear();
            scope.members.for_each(|node| {
                attached.push(node);
                out.push(node);
            });
            self.add_path(new, &attached, arena);
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn moved(&mut self, arena: &NodeArena, slot: u32, out: &mut Vec<NodeId>) {
        out.clear();
        if !self.0.contains_key(&slot) {
            return;
        }
        self.reconcile_chain(arena, Some(slot), out);
    }

    pub(super) fn parent_of(&self, slot: u32) -> Option<Option<u32>> {
        self.0.get(&slot).map(|s| s.parent)
    }

    pub(super) fn has(&self, slot: u32) -> bool {
        self.0.contains_key(&slot)
    }

    pub(super) fn members(&self, slot: u32) -> Option<&Members> {
        self.0.get(&slot).map(|s| &s.members)
    }

    #[inline(never)]
    pub(super) fn observe(&mut self, arena: &NodeArena, slot: u32) -> Option<&Members> {
        let scope = self.0.get_mut(&slot)?;
        let facts = AncestorFacts::of(arena, slot);
        if scope.facts == facts {
            return None;
        }
        scope.facts = facts;
        Some(&scope.members)
    }
}
