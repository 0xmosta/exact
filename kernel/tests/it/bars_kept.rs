//! A header's search fields and tablists that the author keeps in the page
//! (`appearance: none`, `HeaderShape::kept`; LLP 1141.004 D1), read from the
//! kernel's tree and from a host's mirror of it as words.

use exact_kernel::bars::{fact, header_shape_words, HeaderShape, PROJECTED};
use exact_kernel::{Kernel, NodeType, Op, PropId, PropValue, StyleId, StyleProps, StyleValue};

const ROUTE: u32 = 1;
const HEADER: u32 = 2;
const HEADING: u32 = 3;
const FIRST: u32 = 4;
const SECOND: u32 = 5;
const BOX: u32 = 6;
const KEPT_TABS: u32 = 7;
const BAR_TABS: u32 = 8;
const TAB: u32 = 9;

fn prop(id: u32, prop: PropId, value: &str) -> Op {
    Op::SetProp {
        id,
        prop,
        value: PropValue::Str(value.into()),
    }
}

fn children(id: u32, children: &[u32]) -> Op {
    Op::SetChildren {
        id,
        children: children.to_vec(),
    }
}

fn pressed(id: u32) -> bool {
    id == TAB
}

fn route(parts: &[u32], kept: &[(u32, bool)]) -> Kernel {
    let mut kernel = Kernel::with_monospace();
    let mut ops: Vec<_> = [
        (ROUTE, NodeType::View),
        (HEADER, NodeType::View),
        (HEADING, NodeType::Text),
        (FIRST, NodeType::TextInput),
        (SECOND, NodeType::TextInput),
        (BOX, NodeType::View),
        (KEPT_TABS, NodeType::View),
        (BAR_TABS, NodeType::View),
        (TAB, NodeType::Pressable),
    ]
    .into_iter()
    .map(|(id, node_type)| Op::CreateView { id, node_type })
    .collect();
    ops.extend([
        prop(HEADER, PropId::SemanticTag, "header"),
        prop(HEADING, PropId::AccessibilityRole, "heading"),
        prop(FIRST, PropId::Type, "search"),
        prop(SECOND, PropId::Type, "search"),
        prop(KEPT_TABS, PropId::AccessibilityRole, "tablist"),
        prop(BAR_TABS, PropId::AccessibilityRole, "tablist"),
        prop(TAB, PropId::AccessibilityRole, "tab"),
        children(KEPT_TABS, &[TAB]),
        children(BOX, if parts.contains(&BOX) { &[FIRST] } else { &[] }),
        children(HEADER, parts),
        children(ROUTE, &[HEADER]),
        Op::AttachRoot { id: ROUTE },
    ]);
    for &(id, written) in kept {
        let mut patch = StyleProps::default();
        patch
            .set_dynamic(StyleId::Appearance, &StyleValue::Text("none".into()))
            .unwrap();
        if written {
            patch.written = patch.mask;
        }
        ops.push(Op::SetStyle {
            id,
            patch: Box::new(patch),
        });
    }
    kernel.apply(0, 1, &ops).unwrap();
    kernel
}

/// The route as a host's mirror hands it: its nodes in preorder, and their
/// words.
fn mirror(kernel: &Kernel) -> (Vec<u32>, Vec<u32>) {
    fn walk(kernel: &Kernel, id: u32, nodes: &mut Vec<u32>, words: &mut Vec<u32>) {
        let node = kernel.node(id).unwrap();
        let children = node.children();
        nodes.push(id);
        words.extend([
            fact::of(&node.facts(), pressed(id), false, None),
            children.len() as u32,
        ]);
        for child in children {
            walk(kernel, child, nodes, words);
        }
    }
    let (mut nodes, mut words) = (Vec::new(), Vec::new());
    walk(kernel, ROUTE, &mut nodes, &mut words);
    (nodes, words)
}

fn assert_bar(
    kernel: &Kernel,
    heading: Option<u32>,
    search: Option<u32>,
    segments: Option<u32>,
    kept: &[u32],
) {
    let level = if heading.is_some() { 2 } else { 0 };
    assert_eq!(
        kernel.header_shape(ROUTE, None, false, &pressed).unwrap(),
        HeaderShape {
            header: HEADER,
            heading,
            level,
            leading: vec![],
            trailing: vec![],
            items: vec![],
            unseen: vec![],
            search,
            segments,
            kept: kept.to_vec(),
            tap: None,
        }
    );

    let (nodes, words) = mirror(kernel);
    let place = |id| nodes.iter().position(|&node| node == id).unwrap() as u32;
    let optional = |id: Option<u32>| id.map_or(0, |id| place(id) + 1);
    assert_eq!(
        header_shape_words(&words, PROJECTED).unwrap(),
        [
            place(HEADER),
            optional(heading),
            level,
            0,
            optional(search),
            optional(segments),
            0,
            0,
            0,
            0,
        ]
    );
}

#[test]
fn a_kept_search_field_or_tablist_leaves_its_place_to_the_next() {
    let kernel = route(
        &[HEADING, FIRST, KEPT_TABS, SECOND, BAR_TABS],
        &[(FIRST, true), (KEPT_TABS, true)],
    );
    assert_bar(
        &kernel,
        Some(HEADING),
        Some(SECOND),
        Some(BAR_TABS),
        &[FIRST, KEPT_TABS],
    );
    let kernel = route(&[HEADING, FIRST], &[(FIRST, true)]);
    assert_bar(&kernel, Some(HEADING), None, None, &[FIRST]);
}

#[test]
fn a_box_written_appearance_none_keeps_the_field_it_holds() {
    let kernel = route(&[HEADING, BOX, SECOND], &[(BOX, true)]);
    assert_bar(&kernel, Some(HEADING), Some(SECOND), None, &[FIRST]);
}

#[test]
fn appearance_none_implied_and_not_written_keeps_nothing() {
    let kernel = route(&[HEADING, FIRST, SECOND], &[(FIRST, false)]);
    assert_bar(&kernel, Some(HEADING), Some(FIRST), None, &[]);
}

#[test]
fn a_kept_field_counts_toward_a_bar_with_no_title() {
    for first in [FIRST, BOX] {
        let kernel = route(&[first], &[(first, true)]);
        assert_bar(&kernel, None, None, None, &[FIRST]);
        let kernel = route(&[first, SECOND], &[(first, true)]);
        assert_bar(&kernel, None, Some(SECOND), None, &[FIRST]);
    }
}

/// The header's own `appearance: none` makes it no bar (`header_bar`); it
/// does not keep the fields its shape reads.
#[test]
fn a_headers_own_opt_out_keeps_none_of_its_fields() {
    let kernel = route(&[HEADING, FIRST], &[(HEADER, true)]);
    assert_eq!(kernel.header_shape(ROUTE, None, false, &pressed), None);
    let (nodes, words) = mirror(&kernel);
    let first = nodes.iter().position(|&node| node == FIRST).unwrap() as u32;
    assert_eq!(header_shape_words(&words, 0).unwrap()[4], first + 1);
}
