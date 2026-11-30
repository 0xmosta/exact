//! Cross-platform `position: fixed` layout, containing blocks, stacking context,
//! and scroll-extent exclusion (LLP 1083.001).
use exact_kernel::*;

fn patch(rows: &[(StyleId, StyleValue)]) -> Box<StyleProps> {
    let mut s = StyleProps::default();
    for (id, value) in rows {
        s.set_dynamic(*id, value).unwrap();
    }
    Box::new(s)
}

#[test]
fn viewport_fixed_sizes_against_viewport_escapes_relative_and_skips_scroll_extent() {
    let mut k = Kernel::with_monospace();
    let ops = vec![
        Op::CreateView {
            id: 1,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 2,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 3,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 4,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 5,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 6,
            node_type: NodeType::View,
        },
        Op::SetStyle {
            id: 1,
            patch: patch(&[(StyleId::Width, StyleValue::Number(400.0))]),
        },
        // Tall flow child pushes root height to 2000 while viewport is 400x600.
        Op::SetStyle {
            id: 2,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("relative".into())),
                (StyleId::MarginTop, StyleValue::Number(100.0)),
                (StyleId::MarginLeft, StyleValue::Number(40.0)),
                (StyleId::Width, StyleValue::Number(200.0)),
                (StyleId::Height, StyleValue::Number(1900.0)),
            ]),
        },
        // Fixed header nested inside the relative box escapes it to the viewport.
        Op::SetStyle {
            id: 3,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Top, StyleValue::Number(0.0)),
                (StyleId::Left, StyleValue::Number(0.0)),
                (StyleId::Right, StyleValue::Number(0.0)),
                (StyleId::Height, StyleValue::Number(56.0)),
            ]),
        },
        // Fixed footer anchored to bottom=0 lands at viewport height (600 - 48 = 552), not 2000.
        Op::SetStyle {
            id: 4,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Bottom, StyleValue::Number(0.0)),
                (StyleId::Left, StyleValue::Number(0.0)),
                (StyleId::Right, StyleValue::Number(0.0)),
                (StyleId::Height, StyleValue::Number(48.0)),
            ]),
        },
        // Percentage height resolves against the viewport height (600).
        Op::SetStyle {
            id: 5,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Top, StyleValue::Number(0.0)),
                (StyleId::Left, StyleValue::Number(0.0)),
                (StyleId::Width, StyleValue::Text("100%".into())),
                (StyleId::Height, StyleValue::Text("100%".into())),
            ]),
        },
        // Off-bottom fixed box does not enlarge the root's scroll extent.
        Op::SetStyle {
            id: 6,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Top, StyleValue::Number(5000.0)),
                (StyleId::Left, StyleValue::Number(0.0)),
                (StyleId::Width, StyleValue::Number(100.0)),
                (StyleId::Height, StyleValue::Number(100.0)),
            ]),
        },
        Op::SetChildren {
            id: 2,
            children: vec![3, 4, 5, 6],
        },
        Op::SetChildren {
            id: 1,
            children: vec![2],
        },
        Op::AttachRoot { id: 1 },
    ];
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, Offer::definite(400.0, 600.0)).unwrap();

    assert_eq!(k.node(1).unwrap().frame.height, 2000.0);
    let header = k.node(3).unwrap();
    assert_eq!(
        (
            header.frame.x,
            header.frame.y,
            header.frame.width,
            header.frame.height
        ),
        (0.0, 0.0, 400.0, 56.0)
    );
    assert_eq!(
        header.fixed_containing_block(),
        Some(FixedContainingBlock::Viewport)
    );
    let footer = k.node(4).unwrap();
    assert_eq!(
        (
            footer.frame.x,
            footer.frame.y,
            footer.frame.width,
            footer.frame.height
        ),
        (0.0, 552.0, 400.0, 48.0)
    );
    let full = k.node(5).unwrap();
    assert_eq!((full.frame.width, full.frame.height), (400.0, 600.0));
    let root = k.node(1).unwrap();
    assert_eq!(
        root.content,
        (240.0, 2000.0),
        "viewport-fixed boxes do not enlarge root scroll extent"
    );
}

#[test]
fn position_fixed_creates_a_stacking_context_even_with_auto_z_index() {
    let mut k = Kernel::with_monospace();
    let ops = vec![
        Op::CreateView {
            id: 1,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 2,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 3,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 4,
            node_type: NodeType::View,
        },
        Op::SetStyle {
            id: 1,
            patch: patch(&[
                (StyleId::Width, StyleValue::Number(200.0)),
                (StyleId::Height, StyleValue::Number(200.0)),
            ]),
        },
        // Node 2 is fixed with z-index: auto; its child 3 has z-index: 999.
        // Because node 2 creates a stacking context, node 3 is trapped inside node 2
        // and paints BEFORE later sibling node 4 (z-index: 1).
        Op::SetStyle {
            id: 2,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Top, StyleValue::Number(0.0)),
                (StyleId::Left, StyleValue::Number(0.0)),
                (StyleId::Width, StyleValue::Number(100.0)),
                (StyleId::Height, StyleValue::Number(100.0)),
            ]),
        },
        Op::SetStyle {
            id: 3,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("relative".into())),
                (StyleId::ZIndex, StyleValue::Number(999.0)),
                (StyleId::Width, StyleValue::Number(50.0)),
                (StyleId::Height, StyleValue::Number(50.0)),
            ]),
        },
        Op::SetStyle {
            id: 4,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("relative".into())),
                (StyleId::ZIndex, StyleValue::Number(1.0)),
                (StyleId::Width, StyleValue::Number(100.0)),
                (StyleId::Height, StyleValue::Number(100.0)),
            ]),
        },
        Op::SetChildren {
            id: 2,
            children: vec![3],
        },
        Op::SetChildren {
            id: 1,
            children: vec![2, 4],
        },
        Op::AttachRoot { id: 1 },
    ];
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, Offer::definite(200.0, 200.0)).unwrap();
    let order: Vec<ViewId> = k.paint_order().into_iter().map(|(id, _)| id).collect();
    let pos_3 = order.iter().position(|&id| id == 3).unwrap();
    let pos_4 = order.iter().position(|&id| id == 4).unwrap();
    assert!(
        pos_3 < pos_4,
        "child of position:fixed (z=999) is trapped in its stacking context before z=1 sibling: {order:?}"
    );
}

#[test]
fn css_fixed_containing_block_dynamic_toggle_reparents_and_relayouts() {
    let mut k = Kernel::with_monospace();
    let ops = vec![
        Op::CreateView {
            id: 1,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 2,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 3,
            node_type: NodeType::View,
        },
        Op::SetStyle {
            id: 1,
            patch: patch(&[
                (StyleId::Width, StyleValue::Number(500.0)),
                (StyleId::Height, StyleValue::Number(500.0)),
            ]),
        },
        Op::SetStyle {
            id: 2,
            patch: patch(&[
                (StyleId::MarginLeft, StyleValue::Number(50.0)),
                (StyleId::MarginTop, StyleValue::Number(40.0)),
                (StyleId::Width, StyleValue::Number(200.0)),
                (StyleId::Height, StyleValue::Number(150.0)),
            ]),
        },
        Op::SetStyle {
            id: 3,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Right, StyleValue::Number(10.0)),
                (StyleId::Bottom, StyleValue::Number(10.0)),
                (StyleId::Width, StyleValue::Number(30.0)),
                (StyleId::Height, StyleValue::Number(20.0)),
            ]),
        },
        Op::SetChildren {
            id: 2,
            children: vec![3],
        },
        Op::SetChildren {
            id: 1,
            children: vec![2],
        },
        Op::AttachRoot { id: 1 },
    ];
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, Offer::definite(500.0, 500.0)).unwrap();

    // Initially no transform/filter -> fixed to viewport (500x500).
    assert!(!k.node(2).unwrap().is_fixed_containing_block());
    assert_eq!(
        k.node(3).unwrap().fixed_containing_block(),
        Some(FixedContainingBlock::Viewport)
    );
    assert_eq!(
        (k.node(3).unwrap().frame.x, k.node(3).unwrap().frame.y),
        (460.0, 470.0)
    );

    // Adding `translate` turns node 2 into a fixed containing block (200x150 at 50,40).
    k.apply(
        1,
        2,
        &[Op::SetStyle {
            id: 2,
            patch: patch(&[(StyleId::Translate, StyleValue::Text("10px 0px".into()))]),
        }],
    )
    .unwrap();
    k.compute_layout(1, Offer::definite(500.0, 500.0)).unwrap();
    assert!(k.node(2).unwrap().is_fixed_containing_block());
    assert_eq!(
        k.node(3).unwrap().fixed_containing_block(),
        Some(FixedContainingBlock::Ancestor(2))
    );
    // Relative to node 2 (50,40, 200x150): right=10 -> x=50+200-10-30=210; bottom=10 -> y=40+150-10-20=160.
    assert_eq!(
        (k.node(3).unwrap().frame.x, k.node(3).unwrap().frame.y),
        (210.0, 160.0)
    );

    // Removing `translate` restores viewport containing block.
    k.apply(
        2,
        3,
        &[Op::ClearStyle {
            id: 2,
            mask: StyleMask::of(StyleId::Translate),
            written: false,
        }],
    )
    .unwrap();
    k.compute_layout(1, Offer::definite(500.0, 500.0)).unwrap();
    assert!(!k.node(2).unwrap().is_fixed_containing_block());
    assert_eq!(
        k.node(3).unwrap().fixed_containing_block(),
        Some(FixedContainingBlock::Viewport)
    );
    assert_eq!(
        (k.node(3).unwrap().frame.x, k.node(3).unwrap().frame.y),
        (460.0, 470.0)
    );
}

#[test]
fn host_block_contains_fixed_descendants_within_fitted_size() {
    let mut k = Kernel::with_monospace();
    let ops = vec![
        Op::CreateView {
            id: 1,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 2,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 3,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 4,
            node_type: NodeType::View,
        },
        Op::SetStyle {
            id: 1,
            patch: patch(&[(StyleId::Width, StyleValue::Number(800.0))]),
        },
        Op::SetStyle {
            id: 2,
            patch: patch(&[(StyleId::Width, StyleValue::Number(300.0))]),
        },
        Op::SetStyle {
            id: 3,
            patch: patch(&[
                (StyleId::Width, StyleValue::Number(300.0)),
                (StyleId::Height, StyleValue::Number(240.0)),
            ]),
        },
        Op::SetStyle {
            id: 4,
            patch: patch(&[
                (StyleId::PositionType, StyleValue::Text("fixed".into())),
                (StyleId::Left, StyleValue::Number(0.0)),
                (StyleId::Right, StyleValue::Number(0.0)),
                (StyleId::Bottom, StyleValue::Number(0.0)),
                (StyleId::Height, StyleValue::Number(40.0)),
            ]),
        },
        Op::SetChildren {
            id: 2,
            children: vec![3, 4],
        },
        Op::SetChildren {
            id: 1,
            children: vec![2],
        },
        Op::AttachRoot { id: 1 },
    ];
    k.apply(0, 1, &ops).unwrap();
    k.set_host_block(
        2,
        Some(HostBlock {
            tactic: Default::default(),
            width: BlockAxis::Is(300.0),
            height: BlockAxis::Fit(500.0),
        }),
    )
    .unwrap();
    k.compute_layout(1, Offer::definite(800.0, 900.0)).unwrap();

    assert_eq!(
        k.node(4).unwrap().fixed_containing_block(),
        Some(FixedContainingBlock::Block(2))
    );
    let bar = k.node(4).unwrap().frame;
    assert_eq!(
        (bar.x, bar.y, bar.width, bar.height),
        (0.0, 200.0, 300.0, 40.0),
        "fixed child in a Fit-height HostBlock pins to the fitted height (240 - 40 = 200)"
    );
}
