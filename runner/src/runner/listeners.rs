//! The event kinds the runner's live views handle, for a host that attaches
//! listeners.
use super::*;

impl<D: DataSource> Runner<D> {
    /// The event kinds a view handles, for a host that attaches listeners.
    pub fn handlers_of(&self, view: ViewId) -> Vec<EventKind> {
        let Some(node) = self
            .ids
            .site(view)
            .filter(|_| self.kernel.node(view).is_some())
        else {
            return Vec::new();
        };
        self.plan
            .node(node)
            .handlers
            .iter()
            .map(|h| self.plan.handler(h).event)
            .collect()
    }

    /// Whether a live view handles any of `kinds`, from the views the runner
    /// created, without collecting them (LLP 1094.000 D15: a window whose
    /// nodes hear a drag's events scrolls under a drag).
    pub fn hears_any(&self, kinds: &[EventKind]) -> bool {
        self.ids.sites().any(|(view, node)| {
            let handlers = self.plan.node(node).handlers;
            handlers.len > 0
                && handlers
                    .iter()
                    .any(|h| kinds.contains(&self.plan.handler(h).event))
                && self.kernel.node(view).is_some()
        })
    }

    /// All live listener declarations (bulk host creation), from the views
    /// the runner created — no tree walk.
    pub fn handlers(&self) -> exact_kernel::SortedMap<ViewId, Vec<EventKind>> {
        self.ids
            .sites()
            .filter(|(view, node)| {
                self.plan.node(*node).handlers.len > 0 && self.kernel.node(*view).is_some()
            })
            .map(|(view, node)| {
                let handlers = self.plan.node(node).handlers;
                (
                    view,
                    handlers
                        .iter()
                        .map(|h| self.plan.handler(h).event)
                        .collect(),
                )
            })
            .collect()
    }
}
