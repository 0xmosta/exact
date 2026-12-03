//! Native threshold-zero observations. @ref LLP 1005 §Intersection visibility.
use super::{DataSource, Runner};
use exact_kernel::{id::IdMap, NodeKey, ViewId};

/// One sampled entry; its generation and observer options travel with the sample.
#[derive(Debug, Clone)]
pub struct Intersection {
    /// The mounted view that owns the handler.
    pub view: ViewId,
    /// Edge contact counts as intersecting, even when the area is zero.
    pub is_intersecting: bool,
    /// The clipped area divided by the target's bounding box area.
    pub intersection_ratio: f64,
    key: NodeKey,
    root: Option<NodeKey>,
    margin: String,
}

/// Live observations keyed by node generation, keeping registration order.
#[derive(Debug, Default)]
pub(super) struct Intersections {
    next_order: u64,
    observed: IdMap<NodeKey, Observed>,
    /// Largest `observed.capacity()` seen since the current table was built.
    /// `HashMap::capacity()` reports `len + growth_left`, which drops under
    /// tombstones even when the backing bucket table stays large.
    peak_capacity: usize,
    #[cfg(test)]
    last_sites_visited: usize,
}

#[derive(Debug, Clone)]
struct Observed {
    order: u64,
    root: Option<NodeKey>,
    margin: String,
    is_intersecting: bool,
}

/// Below this capacity, pruning keeps the existing table to avoid allocation
/// churn on ordinary pages; above it, sparse tables rebuild so `HashMap::retain`
/// never scans thousands of empty or tombstone buckets after a spike unmounts.
const COMPACT_FLOOR: usize = 64;

impl Intersections {
    fn clear(&mut self) {
        self.observed.clear();
        self.compact();
    }

    fn retain(&mut self, mut live: impl FnMut(NodeKey) -> bool) {
        if !self.observed.is_empty() {
            self.observed.retain(|&key, _| live(key));
        }
        self.compact();
    }

    fn compact(&mut self) {
        debug_assert!(self.observed.capacity() <= self.peak_capacity);
        if self.peak_capacity <= COMPACT_FLOOR {
            return;
        }
        let len = self.observed.len();
        if len == 0 {
            self.observed = IdMap::default();
            self.peak_capacity = 0;
        } else if len.saturating_mul(4) < self.peak_capacity {
            let mut rebuilt =
                IdMap::with_capacity_and_hasher(len.saturating_mul(2), Default::default());
            rebuilt.extend(self.observed.drain());
            self.observed = rebuilt;
            self.peak_capacity = self.observed.capacity();
        }
        debug_assert!(self.observed.capacity() <= self.peak_capacity);
        debug_assert!(
            self.peak_capacity <= COMPACT_FLOOR || self.peak_capacity <= len.saturating_mul(4)
        );
    }

    #[cfg(debug_assertions)]
    fn all_dead(&self, mut is_dead: impl FnMut(NodeKey) -> bool) -> bool {
        self.observed.keys().all(|&key| is_dead(key))
    }

    fn get(&self, key: NodeKey) -> Option<&Observed> {
        self.observed.get(&key)
    }

    fn record(&mut self, entry: &Intersection) {
        if let Some(old) = self.observed.get_mut(&entry.key) {
            if old.root == entry.root && old.margin == entry.margin {
                old.is_intersecting = entry.is_intersecting;
                return;
            }
            old.order = next_order(&mut self.next_order);
            old.root = entry.root;
            old.margin.clone_from(&entry.margin);
            old.is_intersecting = entry.is_intersecting;
            return;
        }
        let order = next_order(&mut self.next_order);
        self.observed.insert(
            entry.key,
            Observed {
                order,
                root: entry.root,
                margin: entry.margin.clone(),
                is_intersecting: entry.is_intersecting,
            },
        );
        self.peak_capacity = self.peak_capacity.max(self.observed.capacity());
    }
}

fn next_order(next: &mut u64) -> u64 {
    assert!(*next < u64::MAX, "intersection observation order exhausted");
    let order = *next;
    *next += 1;
    order
}

impl<D: DataSource> Runner<D> {
    /// Sample mounted handlers after layout or a reported scroll. Ratio-only
    /// changes are silent. A new authored root or margin starts an observation.
    pub fn intersect_due(&mut self) -> Vec<Intersection> {
        #[cfg(test)]
        {
            self.intersections.last_sites_visited = 0;
        }
        if self.kernel.is_detached() || self.ids.intersect_views().is_empty() {
            #[cfg(debug_assertions)]
            if !self.kernel.is_detached() {
                let arena = self.kernel.arena();
                debug_assert!(
                    self.intersections
                        .all_dead(|key| arena.resolve(key).is_none()),
                    "live intersection observation without an indexed intersect view"
                );
            }
            self.intersections.clear();
            return Vec::new();
        }
        let Self {
            kernel,
            scrolled,
            ids,
            intersections,
            #[cfg(debug_assertions)]
            sites,
            ..
        } = self;
        #[cfg(debug_assertions)]
        for &view in ids.intersect_views() {
            debug_assert!(
                ids.site(view).is_some_and(|node| sites.has_intersect(node)),
                "intersect index holds non-intersect view {view}"
            );
        }
        let arena = kernel.arena();
        intersections.retain(|key| arena.resolve(key).is_some());
        let mut due: Vec<(u64, Intersection)> = Vec::new();
        ids.retain_intersect(|view| {
            #[cfg(test)]
            {
                intersections.last_sites_visited += 1;
            }
            let Some(key) = arena.key_of(view) else {
                return false;
            };
            let (root, margin, is_intersecting, intersection_ratio) =
                crate::geometry::intersection(kernel, scrolled, view);
            // Native viewport publication refines the implicit root without repeating its initial entry
            let root = match root {
                Some(crate::geometry::IntersectionRoot::Element(key)) => Some(key),
                _ => None,
            };
            let order = match intersections.get(key) {
                Some(old) if old.root == root && old.margin == margin => {
                    if old.is_intersecting == is_intersecting {
                        return true;
                    }
                    old.order
                }
                _ => u64::MAX,
            };
            due.push((
                order,
                Intersection {
                    view,
                    key,
                    root,
                    margin: margin.to_owned(),
                    is_intersecting,
                    intersection_ratio,
                },
            ));
            true
        });
        // Existing observations keep registration order through keyed moves.
        // Fresh view ids are monotonic in mount order; changed options reobserve
        // at the end of their group, just like the browser adapter.
        due.sort_unstable_by_key(|(order, entry)| (*order, entry.view));
        debug_assert!(due
            .windows(2)
            .all(|w| (w[0].0, w[0].1.view) < (w[1].0, w[1].1.view)));
        due.into_iter().map(|(_, entry)| entry).collect()
    }

    /// Mark before dispatch. False means an earlier handler removed/recycled
    /// the sampled view; its queued entry must not reach the replacement.
    pub fn intersect_delivered(&mut self, entry: &Intersection) -> bool {
        if self.kernel.arena().resolve(entry.key).is_none() {
            return false;
        }
        self.intersections.record(entry);
        true
    }

    #[cfg(test)]
    pub(super) fn last_intersect_sites_visited(&self) -> usize {
        self.intersections.last_sites_visited
    }

    /// A scroll container the host presents now stands at `(left, top)` CSS
    /// px, or the page does (`None`). Noted, never dispatched from this call.
    pub fn scrolled(&mut self, view: Option<ViewId>, left: f64, top: f64) {
        self.scrolled.note(&self.kernel, view, left, top);
    }

    /// Where the host last showed a scroll container, or the page (`None`),
    /// in CSS px; zero for one it has noted no offset for.
    pub fn scroll_offset(&self, view: Option<ViewId>) -> (f64, f64) {
        self.scrolled.shown(&self.kernel, view)
    }
}

#[cfg(test)]
#[path = "intersect_tests.rs"]
mod tests;
