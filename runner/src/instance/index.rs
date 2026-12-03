//! Immutable plan indexing and each runner's evaluated binding values.
use super::*;

type SiteParent = (Option<NodesId>, Option<ArmsId>);

/// Child sites shared by runners of one immutable plan; evaluated values stay local.
#[derive(Debug)]
pub struct SiteIndex {
    pub(crate) data: std::sync::Arc<SiteData>,
    pub(super) keyframes: bridge::KeyframesTable,
    pub(super) resolve_keyframes: bridge::KeyframesLink,
    /// Values may contain runner-owned references; only indexing is shared.
    pub(super) constants: RefCell<BTreeMap<u32, Value>>,
}

#[derive(Debug)]
pub(crate) struct SiteData {
    groups: Vec<(SiteParent, std::ops::Range<usize>)>,
    sites: Vec<(u32, Site)>,
    pub(super) contains_regions: Vec<bool>,
    pub(super) may_be_list: Vec<bool>,
    pub(super) contains_collections: Vec<bool>,
    pub(super) region_contains_collections: Vec<bool>,
    pub(super) nonconst_prefix: Vec<u32>,
    pub(super) deps: Deps,
    pub(super) projections: Vec<vm::Prepared>,
    /// The type and family tokens that vary by an app axis, sorted.
    varying_type: Vec<Box<str>>,
    /// Whether each plan node handles `EventKind::Intersect`; empty when no
    /// handler in the plan does.
    intersect_nodes: Vec<bool>,
}

impl SiteIndex {
    /// Index the exact parent/arm pair, preserving authored order and rank
    /// ties, with every capability linked.
    pub fn new(plan: &Plan) -> Self {
        Self::linked(plan, crate::RunnerLinks::ALL.keyframes)
    }

    /// [`SiteIndex::new`], resolving keyframes as `keyframes` links.
    pub fn linked(plan: &Plan, keyframes: bridge::KeyframesLink) -> Self {
        let mut entries = Vec::with_capacity(plan.nodes.len() + plan.regions.len());
        for (i, n) in plan.nodes.iter().enumerate() {
            entries.push(((n.parent, n.arm), n.order, Site::Node(NodesId(i as u32))));
        }
        for (i, r) in plan.regions.iter().enumerate() {
            entries.push((
                (r.parent, r.arm),
                r.order,
                Site::Region(RegionsId(i as u32)),
            ));
        }
        let key = |i: usize| (entries[i].0, entries[i].1, entries[i].2.rank());
        let order = stable_order(entries.len(), &|i, j| key(i) < key(j));
        let mut groups: Vec<(SiteParent, std::ops::Range<usize>)> = Vec::new();
        let mut sites = Vec::with_capacity(entries.len());
        for (parent, order, site) in order.into_iter().map(|i| entries[i]) {
            let end = sites.len() + 1;
            if let Some((previous, range)) = groups
                .last_mut()
                .filter(|(previous, _)| *previous == parent)
            {
                debug_assert_eq!(*previous, parent);
                range.end = end;
            } else {
                groups.push((parent, sites.len()..end));
            }
            sites.push((order, site));
        }
        groups.shrink_to_fit();
        // Only a region can hold instance storage. Mark the plain nodes whose
        // children the owner walk may need, including nodes not realized yet.
        let mut contains_regions = vec![false; plan.nodes.len()];
        for region in &plan.regions {
            let mut parent = region.parent;
            while let Some(node) = parent {
                let marked = &mut contains_regions[node.0 as usize];
                if *marked {
                    break;
                }
                *marked = true;
                parent = plan.node(node).parent;
            }
        }
        let mut may_be_list = vec![false; plan.nodes.len()];
        let mut contains_collections = vec![false; plan.nodes.len()];
        let mut region_contains_collections = vec![false; plan.regions.len()];
        let mut list_work: Vec<Site> = Vec::new();
        for (i, n) in plan.nodes.iter().enumerate() {
            let mut has_virtualized = false;
            for b in n.bindings.iter() {
                let b = plan.binding(b);
                if b.kind == BindingKind::Prop {
                    if b.id == exact_kernel::PropId::Virtualized as u16 {
                        may_be_list[i] = true;
                        has_virtualized = true;
                    } else if matches!(
                        b.id,
                        id if id == exact_kernel::PropId::ReachMargin as u16
                            || id == exact_kernel::PropId::InitialItemCount as u16
                            || id == exact_kernel::PropId::ScrollFollowEnd as u16
                            || id == exact_kernel::PropId::KeepMounted as u16
                            || id == exact_kernel::PropId::ScrollStart as u16
                            || id == exact_kernel::PropId::EstimatedItemHeight as u16
                            || id == exact_kernel::PropId::EstimatedItemWidth as u16
                    ) {
                        may_be_list[i] = true;
                    }
                }
            }
            if has_virtualized {
                list_work.push(Site::Node(NodesId(i as u32)));
            }
        }
        while let Some(site) = list_work.pop() {
            let (parent, arm) = match site {
                Site::Node(n) => {
                    let row = plan.node(n);
                    (row.parent, row.arm)
                }
                Site::Region(r) => {
                    let row = plan.region(r);
                    (row.parent, row.arm)
                }
            };
            if let Some(p) = parent {
                if !contains_collections[p.0 as usize] {
                    contains_collections[p.0 as usize] = true;
                    list_work.push(Site::Node(p));
                }
            }
            if let Some(a) = arm {
                let r = plan.arm(a).region;
                if !region_contains_collections[r.0 as usize] {
                    region_contains_collections[r.0 as usize] = true;
                    list_work.push(Site::Region(r));
                }
            }
        }
        use exact_kernel::style::theme::Kind;
        let mut varying_type: Vec<Box<str>> = plan
            .theme
            .iter()
            .filter(|r| {
                matches!(Kind::of(r.kind), Some(Kind::Type | Kind::Family)) && r.slices.len > 0
            })
            .map(|r| plan.str(r.name).into())
            .collect();
        varying_type.sort_unstable();
        let has_intersect = plan
            .handlers
            .iter()
            .any(|h| h.event == exact_plan::EventKind::Intersect);
        let intersect_nodes: Vec<bool> = if has_intersect {
            plan.nodes
                .iter()
                .map(|n| {
                    n.handlers
                        .iter()
                        .any(|h| plan.handler(h).event == exact_plan::EventKind::Intersect)
                })
                .collect()
        } else {
            Vec::new()
        };
        debug_assert!(intersect_nodes.is_empty() || intersect_nodes.len() == plan.nodes.len());
        let mut index = Self {
            data: std::sync::Arc::new(SiteData {
                groups,
                sites,
                contains_regions,
                may_be_list,
                contains_collections,
                region_contains_collections,
                nonconst_prefix: Vec::new(),
                deps: Deps::default(),
                projections: plan
                    .bindings
                    .iter()
                    .map(|b| vm::Prepared::new(plan.code(b.expr)))
                    .collect(),
                varying_type,
                intersect_nodes,
            }),
            keyframes: bridge::keyframes(plan),
            resolve_keyframes: keyframes,
            constants: RefCell::default(),
        };
        let deps = Deps::new(plan, &index);
        let mut nonconst_prefix = Vec::with_capacity(plan.bindings.len() + 1);
        let mut acc = 0u32;
        nonconst_prefix.push(0);
        for b in 0..plan.bindings.len() {
            if !deps.bindings[b].is_constant() {
                acc += 1;
            }
            nonconst_prefix.push(acc);
        }
        let data = std::sync::Arc::get_mut(&mut index.data).unwrap();
        data.deps = deps;
        data.nonconst_prefix = nonconst_prefix;
        index
    }

    pub(crate) fn sharing(
        plan: &Plan,
        data: std::sync::Arc<SiteData>,
        keyframes: bridge::KeyframesLink,
    ) -> Self {
        Self {
            data,
            keyframes: bridge::keyframes(plan),
            resolve_keyframes: keyframes,
            constants: RefCell::default(),
        }
    }

    /// What every binding, site, derive and resource argument reads.
    pub(crate) fn deps(&self) -> &Deps {
        &self.data.deps
    }

    /// What a region's row body reads outside its own item and position.
    pub fn row_dependencies(&self, region: RegionsId) -> RowDependencies {
        self.data.deps.row_dependencies(region.0 as usize)
    }

    /// Whether `name` is a type or family token that varies by an app axis.
    pub(super) fn varying_type(&self, name: &str) -> bool {
        (self.data.varying_type)
            .binary_search_by(|n| (**n).cmp(name))
            .is_ok()
    }

    /// Whether site `node` has child sites: nodes, or regions, in any arm.
    pub(super) fn has_children(&self, node: NodesId) -> bool {
        let groups = &self.data.groups;
        let at = groups.partition_point(|((parent, _), _)| *parent < Some(node));
        groups
            .get(at)
            .is_some_and(|((parent, _), _)| *parent == Some(node))
    }

    /// Whether site `node` handles `EventKind::Intersect`.
    pub(crate) fn has_intersect(&self, node: NodesId) -> bool {
        if self.data.intersect_nodes.is_empty() {
            return false;
        }
        debug_assert!((node.0 as usize) < self.data.intersect_nodes.len());
        self.data.intersect_nodes[node.0 as usize]
    }

    pub(super) fn children(&self, parent: Option<NodesId>, arm: Option<ArmsId>) -> &[(u32, Site)] {
        self.data
            .groups
            .binary_search_by_key(&(parent, arm), |(key, _)| *key)
            .map_or(&[], |i| &self.data.sites[self.data.groups[i].1.clone()])
    }
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
