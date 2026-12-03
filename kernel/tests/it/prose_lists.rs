use crate::cover::style;
use exact_kernel::{HostCover, Kernel, NodeType, Offer, Op, PropId, StyleId, StyleValue, ViewId};

fn prop(id: ViewId, prop: PropId, value: &str) -> Op {
    Op::SetProp {
        id,
        prop,
        value: value.into(),
    }
}

fn children(id: ViewId, children: &[ViewId]) -> Op {
    Op::SetChildren {
        id,
        children: children.to_vec(),
    }
}

fn list_fixture(outer_first: bool, outer_tag: &str) -> Kernel {
    let mut kernel = Kernel::with_monospace();
    let mut ops = Vec::new();
    for (id, tag, node_type) in [
        (1, "div", NodeType::View),
        (2, outer_tag, NodeType::View),
        (3, "li", NodeType::View),
        (4, "ul", NodeType::View),
        (5, "", NodeType::Text),
        (6, "li", NodeType::View),
        (7, "li", NodeType::View),
        (8, "", NodeType::Text),
    ] {
        ops.push(Op::CreateView { id, node_type });
        if !tag.is_empty() {
            ops.push(prop(id, PropId::SemanticTag, tag));
        }
    }
    // Whole pixels, written on each text: a row its ancestors gave would
    // derive the lists' styles again as they attach.
    for id in [5, 8] {
        ops.push(Op::SetStyle {
            id,
            patch: Box::new(style(&[(
                StyleId::LineHeight,
                StyleValue::Text("20px".into()),
            )])),
        });
    }
    ops.extend([
        prop(5, PropId::Text, "outer"),
        prop(8, PropId::Text, "after"),
        Op::SetStyle {
            id: 6,
            patch: Box::new(style(&[(StyleId::Height, StyleValue::Number(10.0))])),
        },
        Op::SetStyle {
            id: 7,
            patch: Box::new(style(&[(StyleId::Height, StyleValue::Number(10.0))])),
        },
        children(4, &[6]),
    ]);
    let outer = children(2, &[3, 7]);
    let inner = children(3, &[5, 4]);
    ops.extend(if outer_first {
        [outer, inner]
    } else {
        [inner, outer]
    });
    ops.extend([children(1, &[2, 8]), Op::AttachRoot { id: 1 }]);
    kernel.apply(0, 1, &ops).unwrap();
    kernel
}

fn gaps(kernel: &mut Kernel, after: ViewId) -> [f32; 2] {
    kernel
        .compute_layout(1, Offer::definite(390.0, 844.0))
        .unwrap();
    let frame = |id| kernel.node(id).unwrap().frame;
    let (text, list, next) = (frame(5), frame(4), frame(after));
    [
        list.y - (text.y + text.height),
        next.y - (list.y + list.height),
    ]
}

#[test]
fn nested_list_margins_follow_attachment() {
    for outer_first in [false, true] {
        let mut kernel = list_fixture(outer_first, "ul");
        assert_eq!(
            gaps(&mut kernel, 7),
            [0.0, 0.0],
            "outer first: {outer_first}"
        );
        let outer = kernel.node(2).unwrap().frame;
        assert_eq!(outer.y, 16.0);
        assert_eq!(
            kernel.node(8).unwrap().frame.y - (outer.y + outer.height),
            16.0
        );

        if outer_first {
            kernel.apply(0, 2, &[children(1, &[5, 4, 8])]).unwrap();
        } else {
            kernel
                .apply(0, 2, &[children(2, &[7]), children(1, &[2, 3, 8])])
                .unwrap();
        }
        assert_eq!(gaps(&mut kernel, 8), [16.0, 16.0]);

        kernel
            .apply(
                0,
                3,
                &[
                    children(3, &[5, 4]),
                    children(2, &[3, 7]),
                    children(1, &[2, 8]),
                ],
            )
            .unwrap();
        assert_eq!(gaps(&mut kernel, 7), [0.0, 0.0]);

        kernel
            .apply(
                0,
                4,
                &[Op::SetStyle {
                    id: 4,
                    patch: Box::new(style(&[
                        (StyleId::MarginTop, StyleValue::Number(3.0)),
                        (StyleId::MarginBottom, StyleValue::Number(5.0)),
                    ])),
                }],
            )
            .unwrap();
        // Written margins are the list's in a list and out of one.
        kernel
            .apply(0, 5, &[children(2, &[7]), children(1, &[2, 3, 8])])
            .unwrap();
        assert_eq!(gaps(&mut kernel, 8), [3.0, 5.0]);
        kernel
            .apply(0, 6, &[children(2, &[3, 7]), children(1, &[2, 8])])
            .unwrap();
        assert_eq!(gaps(&mut kernel, 7), [3.0, 5.0]);
    }
}

#[test]
fn nested_list_margins_follow_ancestor_tag_changes() {
    let mut kernel = list_fixture(false, "div");
    assert_eq!(gaps(&mut kernel, 7), [16.0, 16.0]);
    kernel
        .apply(0, 2, &[prop(2, PropId::SemanticTag, "ol")])
        .unwrap();
    assert_eq!(gaps(&mut kernel, 7), [0.0, 0.0]);
    kernel
        .apply(
            0,
            3,
            &[Op::ClearProp {
                id: 2,
                prop: PropId::SemanticTag,
            }],
        )
        .unwrap();
    assert_eq!(gaps(&mut kernel, 7), [16.0, 16.0]);
    assert_eq!(kernel.node(2).unwrap().frame.y, 0.0);
}

#[test]
fn list_markers_skip_items_without_boxes() {
    let mut kernel = Kernel::with_monospace();
    let mut ops = Vec::new();
    for (id, tag) in [(1, "ol"), (2, "li"), (3, "li"), (4, "li")] {
        ops.push(Op::CreateView {
            id,
            node_type: NodeType::View,
        });
        ops.push(prop(id, PropId::SemanticTag, tag));
    }
    ops.extend([
        prop(2, PropId::Popover, "auto"),
        children(1, &[2, 3, 4]),
        Op::AttachRoot { id: 1 },
    ]);
    kernel.apply(0, 1, &ops).unwrap();
    let markers = |kernel: &Kernel| {
        kernel
            .node(1)
            .unwrap()
            .list_markers()
            .unwrap()
            .map(|(_, label)| label)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        markers(&kernel),
        [None, Some("1.".into()), Some("2.".into())]
    );
    kernel.set_shown_top_layer([kernel.node(2).unwrap().key]);
    assert_eq!(
        markers(&kernel),
        [Some("1.".into()), Some("2.".into()), Some("3.".into())]
    );
    kernel.set_shown_top_layer([]);
    assert_eq!(
        markers(&kernel),
        [None, Some("1.".into()), Some("2.".into())]
    );

    // A host that shows a popover it covers in the page shows it all the same.
    let menu = kernel.node(2).unwrap().key;
    kernel.set_host_cover(2, Some(HostCover::Whole)).unwrap();
    kernel.set_shown_top_layer([menu]);
    assert_eq!(markers(&kernel)[1], Some("2.".into()));
    // One that stops being a popover and is one again is closed.
    let again = [
        Op::ClearProp {
            id: 2,
            prop: PropId::Popover,
        },
        prop(2, PropId::Popover, "auto"),
    ];
    kernel.apply(0, 2, &again).unwrap();
    assert_eq!(markers(&kernel)[1], Some("1.".into()));
}
