//! A tab panel's children, as their author wrote them (LLP 1075.003 §9.14).
//!
//! The inliner wraps a panel's children in one `if true` arm, which owns the
//! state of the components used in them, and records the arm's tag in
//! `Expanded::lazy_panels`. Lowering's checks and rewrites read an element's
//! children by position, so before any of them runs the arm's contents become
//! the element's children again and the element carries the tag
//! (`Node::Element::panel`). `Lowerer::lower_element_children` opens the arm's
//! region around what the element's children were lowered to. An authored
//! `if true` that survives pruning has no tag in the set and stays an `if`.
//!
//! The panel's own rows are evaluated before its arm exists. A rewrite may
//! read a panel's children for their structure (tags, counts, literal values)
//! and may move the panel's expressions down into them; it must not move an
//! expression written on them up onto the panel or beyond it, where the
//! arm's state cannot be read (`grouped::styled`).

use contract_syntax::{Expr, Node, Rewrite};
use contract_types::Checked;
use std::collections::BTreeSet;

/// `checked` with each panel's arm lifted into its element, or `owned` (the
/// pruned copy, when pruning made one) so changed; `owned` as it is for a
/// program with no panel.
pub(super) fn lift_checked<'a>(
    checked: &Checked<'a>,
    owned: Option<Checked<'a>>,
) -> Option<Checked<'a>> {
    if owned
        .as_ref()
        .unwrap_or(checked)
        .expanded
        .lazy_panels
        .is_empty()
    {
        return owned;
    }
    let mut lifted = owned.unwrap_or_else(|| Checked {
        file: checked.file,
        types: checked.types.clone(),
        expanded: checked.expanded.clone(),
    });
    let tags = std::mem::take(&mut lifted.expanded.lazy_panels);
    let view = std::mem::take(&mut lifted.expanded.root.view);
    lifted.expanded.root.view = lift_view(view, &tags);
    Some(lifted)
}

/// `root_nodes` with the contents of each arm tagged in `tags` as its
/// element's children, and the tag on the element.
pub(super) fn lift_view(root_nodes: Vec<Node>, tags: &BTreeSet<u32>) -> Vec<Node> {
    Node::rewrite_tree(root_nodes, |mut view_node| {
        if let Node::Element {
            children, panel, ..
        } = &mut view_node
        {
            match children.as_mut_slice() {
                [Node::When {
                    tag: arm_tag,
                    then: arm_contents,
                    ..
                }] if tags.contains(arm_tag) => {
                    *panel = Some(*arm_tag);
                    *children = std::mem::replace(arm_contents, Vec::with_capacity(0));
                }
                _ => {}
            }
        }
        Rewrite::Keep(view_node)
    })
}

/// The inverse of [`lift_view`]: each panel element's children in their arm
/// again, as the inliner wrote it, for a reader of the expansion (the Lean
/// embedding, `swipe_rows::expand_row_deletes`).
pub(super) fn restore_view(root_nodes: Vec<Node>) -> Vec<Node> {
    Node::rewrite_tree(root_nodes, |mut node| {
        let Node::Element {
            children,
            panel,
            span,
            ..
        } = &mut node
        else {
            return Rewrite::Keep(node);
        };
        if let Some(tag) = panel.take() {
            *children = vec![Node::When {
                tag,
                cond: Expr::Bool(true, *span),
                then: std::mem::take(children),
                otherwise: Vec::new(),
                span: *span,
            }];
        }
        Rewrite::Keep(node)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_marked_arm_becomes_a_panel_region() {
        let file = contract_syntax::parse(
            r#"component App
  view
    main navigationKey="home" navigationBack="back"
      column role="tabpanel"
        if true
          text "A"
      list role="tabpanel" virtualized=true height=200
        for item in [1] key=item
          row
            text item
"#,
        )
        .unwrap();
        let checked = contract_types::check(&file, |_| false).unwrap();
        let marked = checked.expanded.lazy_panels.first().copied().unwrap();
        let lifted = lift_checked(&checked, None).unwrap();
        let [Node::Element {
            panel, children, ..
        }, list] = lifted.expanded.root.view[0].child_lists()[0]
        else {
            panic!("expected both panels");
        };
        assert!(matches!(
            children.as_slice(),
            [Node::When { tag, cond: Expr::Bool(true, _), .. }] if *tag != marked
        ));
        assert_eq!(*panel, Some(marked));
        assert_eq!(list, &checked.expanded.root.view[0].child_lists()[0][1]);
        assert!(lifted.expanded.lazy_panels.is_empty());
    }
}
