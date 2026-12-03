//! The title's group as chosen by `HeaderTitle` and `Kernel::header_subtitle`.

use super::{
    class_may_hide_or_keep, computed_item, has_press, holds_heading, opted_out, part,
    walks_for_heading, Part,
};
use crate::warnings::{computed, has, literal};
use contract_checking::{Site, Visit};
use contract_syntax::StyleDecl;

/// The title's tap or outermost wrapper without a bar part. `None` lets the
/// walk read the whole header when it is the group or the group is uncertain.
pub(super) fn title_group(header: Visit<'_>, styles: &[StyleDecl]) -> Option<Site> {
    let mut ancestors: Vec<Visit<'_>> = Vec::new();
    let mut chain: Option<Vec<Visit<'_>>> = None;
    for (node, (), entering) in header.regions()[0].events((), |node, _| {
        let kind = part(node);
        (descends(node, &kind) || matches!(kind, Part::Pressable)).then_some(())
    }) {
        if node.is_choice() {
            continue;
        }
        if !entering {
            ancestors.pop();
            continue;
        }
        if matches!(part(node), Part::Heading) {
            if uncertain_placement(node, styles)
                || ancestors
                    .iter()
                    .any(|&a| matches!(part(a), Part::Doubt) || uncertain_placement(a, styles))
            {
                return None;
            }
            match &chain {
                Some(chain)
                    if !chain
                        .iter()
                        .map(|n| n.site())
                        .eq(ancestors.iter().map(|n| n.site())) =>
                {
                    return None
                }
                Some(_) => {}
                None => chain = Some(ancestors.clone()),
            }
        }
        ancestors.push(node);
    }

    let chain = chain?;
    if let Some(tap) = chain.iter().find(|&&node| {
        matches!(part(node), Part::Pressable) && has_press(node) && holds_heading(node)
    }) {
        return Some(tap.site());
    }
    if chain.is_empty() {
        return None;
    }
    // Of the search fields and tablists the author does not keep in the
    // page, only the first is apart.
    let (mut search, mut tablist) = (0, 0);
    for (node, _) in group_parts(header, styles) {
        match part(node) {
            Part::Search if !opted_out(node) => search += 1,
            Part::Tablist if !opted_out(node) => tablist += 1,
            _ => {}
        }
        if search > 1 || tablist > 1 {
            return None;
        }
    }
    for wrapper in chain {
        // A part that is apart however the header shows, and one that may be.
        let (mut apart, mut unsure) = (false, false);
        for (node, chosen) in group_parts(wrapper, styles) {
            let kind = part(node);
            let one = is_apart(node, &kind);
            let shaky = uncertain_placement(node, styles)
                || matches!(kind, Part::Pressable)
                    && node
                        .element()
                        .is_some_and(|(_, _, attrs)| !has(attrs, "press") && computed_item(attrs));
            let unseen = matches!(kind, Part::Doubt) && !node.is_choice();
            apart |= one && !chosen && !shaky;
            unsure |= one && chosen || shaky || unseen;
        }
        if !apart {
            return (!unsure).then(|| wrapper.site());
        }
    }
    None
}

fn is_apart(node: Visit<'_>, kind: &Part) -> bool {
    match kind {
        Part::Pressable => !walks_for_heading(node),
        Part::Status => !holds_heading(node),
        Part::Search | Part::Tablist => true,
        Part::Box | Part::Other => {
            node.element()
                .is_some_and(|(_, _, attrs)| literal(attrs, "role") == Some("status"))
                && !holds_heading(node)
        }
        _ => false,
    }
}

fn descends(node: Visit<'_>, kind: &Part) -> bool {
    !matches!(kind, Part::Hidden | Part::Heading | Part::Text) && !is_apart(node, kind)
}

/// A node can be hidden or can stay in the page, where iOS counts it apart.
/// A class naming a style from another file may say either.
fn uncertain_placement(node: Visit<'_>, styles: &[StyleDecl]) -> bool {
    opted_out(node)
        || class_may_hide_or_keep(node, styles, true)
        || node
            .element()
            .is_some_and(|(_, _, attrs)| computed(attrs, "appearance"))
}

/// Shown nodes reached by the bar's walk, with whether they depend on a
/// choice or repetition. A node with uncertain placement also makes its
/// whole subtree uncertain, so leave that subtree out of the scan.
fn group_parts<'a>(
    parent: Visit<'a>,
    styles: &'a [StyleDecl],
) -> impl Iterator<Item = (Visit<'a>, bool)> {
    parent.regions()[0]
        .walk_regions_with(false, move |node, &chosen| {
            let kind = part(node);
            let descend = descends(node, &kind) && !uncertain_placement(node, styles);
            [descend.then_some(chosen || matches!(kind, Part::Doubt)); 2]
        })
        .filter(|&(node, _)| !matches!(part(node), Part::Hidden))
}
