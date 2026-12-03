//! A route's `header` over the rows lowering resolves: each element's own
//! rows over its class's (`class::rows`). The header lint reads every
//! element through [`HeaderNode`], so a part with a class gets the answer the
//! same part gets with the class's rows written on it.

use contract_checking::{Site, Structure, Visit};
use contract_syntax::{Attr, Expr, Span, StyleDecl};
use std::collections::BTreeMap;

/// The resolved rows of each element with a `class` in one header.
pub(super) struct HeaderRows(BTreeMap<Site, Vec<Attr>>);

impl HeaderRows {
    /// `None` where lowering refuses a class in the header (a style no file
    /// declares, a prop only some of a choice's styles set): lowering says
    /// so, and the lint reads nothing of a header it cannot resolve.
    pub(super) fn new(header: Visit<'_>, styles: &[StyleDecl]) -> Option<Self> {
        let style = |name: &str| {
            styles
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.attrs.as_slice())
        };
        let mut resolved = BTreeMap::new();
        for node in header.subtree().walk() {
            let Some((_, _, attrs)) = node.element() else {
                continue;
            };
            // Where a choice's styles disagree, `class::rows` gives a computed
            // row, which the lint reads as one the element wrote: the benefit
            // wherever it cannot read a computed row.
            if let Some((_, mut rows)) = crate::class::rows(attrs, &style).ok()? {
                rows.extend(attrs.iter().filter(|a| a.name != "class").cloned());
                resolved.insert(node.site(), rows);
            }
        }
        Some(Self(resolved))
    }

    pub(super) fn resolved_node<'a>(&'a self, visit: Visit<'a>) -> HeaderNode<'a> {
        HeaderNode { visit, rows: self }
    }
}

/// A node in a header. It mirrors [`Visit`]; `element` gives the resolved rows.
#[derive(Clone, Copy)]
pub(super) struct HeaderNode<'a> {
    visit: Visit<'a>,
    rows: &'a HeaderRows,
}

impl<'a> HeaderNode<'a> {
    pub(super) fn element(self) -> Option<(&'a str, &'a [Expr], &'a [Attr])> {
        let (tag, positional, attrs) = self.visit.element()?;
        let attrs = self.rows.0.get(&self.site()).map_or(attrs, Vec::as_slice);
        Some((tag, positional, attrs))
    }

    pub(super) fn site(self) -> Site {
        self.visit.site()
    }

    pub(super) fn span(self) -> Span {
        self.visit.span()
    }

    pub(super) fn instance(self) -> Option<u32> {
        self.visit.instance()
    }

    pub(super) fn is_choice(self) -> bool {
        self.visit.is_choice()
    }

    pub(super) fn children(self) -> impl Iterator<Item = Self> {
        self.visit
            .children()
            .map(move |visit| Self { visit, ..self })
    }

    pub(super) fn regions(self) -> [HeaderRegion<'a>; 2] {
        self.visit.regions().map(|region| self.region(region))
    }

    pub(super) fn subtree(self) -> HeaderRegion<'a> {
        self.region(self.visit.subtree())
    }

    fn region(self, region: Structure<'a>) -> HeaderRegion<'a> {
        HeaderRegion {
            region,
            rows: self.rows,
        }
    }
}

/// A region in a header. It mirrors [`Structure`] and yields [`HeaderNode`]s.
#[derive(Clone, Copy)]
pub(super) struct HeaderRegion<'a> {
    region: Structure<'a>,
    rows: &'a HeaderRows,
}

impl<'a> HeaderRegion<'a> {
    pub(super) fn roots(self) -> impl Iterator<Item = HeaderNode<'a>> {
        self.region
            .roots()
            .map(move |visit| self.rows.resolved_node(visit))
    }

    pub(super) fn walk(self) -> impl Iterator<Item = HeaderNode<'a>> {
        self.region
            .walk()
            .map(move |visit| self.rows.resolved_node(visit))
    }

    pub(super) fn walk_regions_with<C: Clone>(
        self,
        context: C,
        mut descend: impl FnMut(HeaderNode<'a>, &C) -> [Option<C>; 2],
    ) -> impl Iterator<Item = (HeaderNode<'a>, C)> {
        self.region
            .walk_regions_with(context, move |visit, state| {
                descend(self.rows.resolved_node(visit), state)
            })
            .map(move |(visit, state)| (self.rows.resolved_node(visit), state))
    }

    pub(super) fn events<C: Clone>(
        self,
        context: C,
        mut descend: impl FnMut(HeaderNode<'a>, &C) -> Option<C>,
    ) -> impl Iterator<Item = (HeaderNode<'a>, C, bool)> {
        self.region
            .events(context, move |visit, state| {
                descend(self.rows.resolved_node(visit), state)
            })
            .map(move |(visit, state, entering)| (self.rows.resolved_node(visit), state, entering))
    }
}
