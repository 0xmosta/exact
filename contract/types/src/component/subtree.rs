//! A child's standalone check, with the action parameters it leaves untyped
//! typed as the expanded root types them. Standalone, a use (`B(run=pick)`)
//! hides what `B` passes to `run`; the expanded root reads `B`'s handlers
//! and calls inlined. So a child that hands an action it cannot type to a
//! component it uses is expanded as the root of its own subtree, and
//! checked again from the types that expansion's check gives its actions.

use super::check_component;
use crate::{ComponentTypes, Sink, Ty, Types};
use contract_syntax::{Binding, Component, Expr, File, Param, RoutesDecl};
use std::collections::{BTreeMap, BTreeSet};

/// The router's slot in a promoted child, and the prefix of an inject its
/// subtree takes from above it: names no author can write.
const ROUTER: &str = "@router";
const ABOVE: &str = "@above:";

/// Check the component at `index`, a child, standalone.
pub(crate) fn check(
    file: &File,
    index: usize,
    types: &mut Types,
    sink: &mut Sink,
) -> ComponentTypes {
    let child = &file.components[index];
    let unannotated = (child.actions.iter().flat_map(|a| &a.params)).any(|p| p.ty.is_none());
    // What a second check of the child must not find the first one left.
    let before = sink.errors.len();
    let lengths = unannotated.then(|| types.shapes.length_reads());
    let standalone = check_component(child, types, None, &[], &[], &[], sink);
    // A child that annotates every parameter has none to seed, and one
    // whose own handlers and calls type them all hands no untyped action on.
    let Some(lengths) = lengths else {
        return standalone;
    };
    let untyped = |name: &str| {
        (child.actions.iter().zip(&standalone.actions))
            .any(|(a, params)| a.name == name && !params.iter().all(Ty::is_complete))
    };
    if !child.hands_on(untyped) {
        return standalone;
    }
    let Some(seed) = expanded_parameters(file, index, types) else {
        return standalone;
    };
    if seed == standalone.actions {
        return standalone;
    }
    // From the seed, the child's own handlers and calls are held to the
    // types its subtree gives (`type-argument` at its own call), and a
    // parameter the subtree leaves untyped is refused at its declaration.
    sink.errors.truncate(before);
    types.shapes.set_length_reads(lengths);
    check_component(child, types, None, &[], &[], &seed, sink)
}

/// The types the expanded root's check gives the parameters of the child's
/// own actions, the child being that root. `None` when its subtree reaches
/// the app's root, whose calls `Shapes::free_calls` does not hold.
fn expanded_parameters(file: &File, index: usize, types: &mut Types) -> Option<Vec<Vec<Ty>>> {
    let child = &file.components[index];
    let reached = file.component_tree(index);
    if reached[0] {
        return None;
    }
    let below: Vec<&Component> = (file.components.iter().zip(&reached).enumerate())
        .filter(|(i, (_, reached))| *i != index && **reached)
        .map(|(_, (c, _))| c)
        .collect();
    let mut root = child.clone();
    // What the components below inject from above the child has the type
    // they declare, whoever mounts the child: an inject of the promoted
    // root, provided under the name they ask for. Not a name the subtree
    // provides to some of them itself, nor one they declare differently:
    // which of them reads which provider is the expansion's to say.
    let mut above: BTreeMap<&str, Option<(Ty, &Param)>> = BTreeMap::new();
    for inject in below.iter().flat_map(|c| &c.injects) {
        let ty = inject
            .ty
            .as_ref()
            .and_then(|t| types.shapes.resolve(t).ok());
        let declared = ty.map(|ty| (ty, inject));
        above
            .entry(&inject.name)
            .and_modify(|first| {
                if first.as_ref().map(|(ty, _)| ty) != declared.as_ref().map(|(ty, _)| ty) {
                    *first = None;
                }
            })
            .or_insert(declared);
    }
    for (name, declared) in above {
        let provided = (below.iter().copied().chain([child]))
            .any(|c| c.provides.iter().any(|p| p.name == name));
        if let (Some((_, inject)), false) = (declared, provided) {
            let above = format!("{ABOVE}{name}");
            root.provides.push(Binding {
                name: name.into(),
                expr: Expr::Ident(above.clone(), inject.span),
                span: inject.span,
            });
            root.injects.push(Param {
                name: above,
                ..inject.clone()
            });
        }
    }
    let promoted = File {
        components: std::iter::once(root)
            .chain(below.into_iter().cloned())
            .collect(),
        // The expander puts the router's slot at state 0, where the check of
        // an expanded root reads it: under a name the child's own cannot
        // meet, since only the app's root reads the router.
        routes: file.routes.as_ref().map(|routes| RoutesDecl {
            slot: ROUTER.into(),
            ..routes.clone()
        }),
        shapes: file.shapes.clone(),
        fns: file.fns.clone(),
        ..File::default()
    };
    let (expanded, _) = contract_syntax::expand_checked(&promoted, false, &BTreeSet::new());
    // The root's own actions lead the expanded root's; the lifted follow.
    debug_assert!((expanded.root.actions.iter().map(|a| &a.name))
        .take(child.actions.len())
        .eq(child.actions.iter().map(|a| &a.name)));
    // Checked as the expanded root is: a literal compared with a value a use
    // substituted is the authored component's to judge. Its refusals are
    // dropped (where the child is mounted the expanded root makes them, and
    // an inject of the child's own has no provider here), and so are its
    // `.length` reads, which are of this expansion's values.
    let comparison = types.shapes.expanded_comparison.replace(Default::default());
    let lengths = std::mem::take(&mut types.shapes.lengths);
    let mut expanded_types = check_component(
        &expanded.root,
        types,
        Some(&expanded.owners),
        &expanded.resource_owners,
        &expanded.task_owners,
        &[],
        &mut Sink::default(),
    );
    types.shapes.lengths = lengths;
    types.shapes.expanded_comparison = comparison;
    expanded_types.actions.truncate(child.actions.len());
    Some(expanded_types.actions)
}

#[cfg(test)]
mod tests;
