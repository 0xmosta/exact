//! LLP 1115.000 D12.2: a bare `font-size` style fills a weight only where
//! nothing above says one. A container moved under a parent that says the
//! weight its own bare style filled computes the same weight, but a bare
//! style below it no longer fills: that paragraph's weight and its metric
//! revision change.
use exact_kernel::*;

fn patch(id: u32, rows: &[(StyleId, StyleValue)]) -> Op {
    let mut s = StyleProps::default();
    for (row, value) in rows {
        s.set_dynamic(*row, value).unwrap();
    }
    Op::SetStyle {
        id,
        patch: Box::new(s),
    }
}

fn children(id: u32, children: &[u32]) -> Op {
    Op::SetChildren {
        id,
        children: children.to_vec(),
    }
}

#[test]
fn a_move_under_a_said_weight_reweights_a_bare_style_below() {
    let style = |s: &'static str| StyleValue::Text(s.into());
    let mut k = Kernel::with_monospace();
    k.apply(
        0,
        0,
        &[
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
                node_type: NodeType::Text,
            },
            patch(2, &[(StyleId::FontWeight, StyleValue::Number(600.0))]),
            patch(4, &[(StyleId::FontSize, style("-exact-headline"))]),
            patch(5, &[(StyleId::FontSize, style("-exact-body"))]),
            Op::SetProp {
                id: 5,
                prop: PropId::Text,
                value: PropValue::Str("Body".into()),
            },
            children(1, &[2, 3]),
            children(3, &[4]),
            children(4, &[5]),
            Op::AttachRoot { id: 1 },
        ],
    )
    .unwrap();
    k.compute_layout(1, Offer::definite(400., 400.)).unwrap();
    let weight = |k: &Kernel, id| k.node(id).unwrap().text_style().font_weight;
    assert_eq!((weight(&k, 4), weight(&k, 5)), (600, 400));
    let before = k.node(5).unwrap().paragraph_stamp().unwrap();
    k.apply(0, 1, &[children(3, &[]), children(2, &[4])])
        .unwrap();
    assert_eq!(
        (weight(&k, 4), weight(&k, 5)),
        (600, 600),
        "said above now: the body's bare weight does not fill"
    );
    let after = k.node(5).unwrap().paragraph_stamp().unwrap();
    assert!(!after.same_metrics(&before), "remeasured at the new weight");
}

// The metric column is process-wide.
fn in_ios_process(test: &str) -> bool {
    const CHILD: &str = "EXACT_TEST_IOS_BODY_MOVE";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("text_style_move::{test}"),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return false;
    }
    exact_kernel::style::metrics::set_column(exact_kernel::style::metrics::Column::Ios);
    true
}

#[test]
fn moving_under_a_same_size_font_source_updates_body_leading() {
    if !in_ios_process("moving_under_a_same_size_font_source_updates_body_leading") {
        return;
    }
    let mut k = Kernel::with_monospace();
    k.set_root_font_size(17.0).unwrap();
    let mut ops: Vec<_> = (1..=5)
        .map(|id| Op::CreateView {
            id,
            node_type: if id == 5 {
                NodeType::Text
            } else {
                NodeType::View
            },
        })
        .collect();
    ops.extend([
        patch(2, &[(StyleId::FontSize, StyleValue::Number(17.0))]),
        patch(5, &[(StyleId::Width, StyleValue::Number(60.0))]),
        Op::SetProp {
            id: 5,
            prop: PropId::Text,
            value: PropValue::Str("A word A word A word".into()),
        },
        children(1, &[2, 3]),
        children(3, &[4]),
        children(4, &[5]),
        Op::AttachRoot { id: 1 },
    ]);
    k.apply(0, 0, &ops).unwrap();
    let offer = Offer::definite(400., 400.);
    k.compute_layout(1, offer).unwrap();
    let node = k.node(5).unwrap();
    assert_eq!(node.text_style().used_line_height(), Some(22.0));
    assert!(node.frame.height > 22.0, "the paragraph wraps");
    let height = node.frame.height;
    let mut stamp = node.paragraph_stamp().unwrap();
    for (epoch, parent, pitch) in [(1, 2, None), (2, 3, Some(22.0))] {
        let receipt = k.apply(0, epoch, &[children(parent, &[4])]).unwrap();
        k.compute_layout(1, offer).unwrap();
        let node = k.node(5).unwrap();
        assert_eq!(node.text_style().used_line_height(), pitch);
        let next = node.paragraph_stamp().unwrap();
        assert!(!next.same_metrics(&stamp), "the pitch changed");
        assert!(
            receipt.touched.contains(&node.key),
            "the host hears the change"
        );
        if pitch.is_some() {
            assert_eq!(node.frame.height, height);
        } else {
            assert!(node.frame.height < height);
        }
        stamp = next;
    }
}

#[test]
fn inherited_body_leading_touches_a_fixed_size_run() {
    if !in_ios_process("inherited_body_leading_touches_a_fixed_size_run") {
        return;
    }
    let mut k = Kernel::with_monospace();
    k.set_root_font_size(17.0).unwrap();
    let mut ops: Vec<_> = (1..=2)
        .map(|id| Op::CreateView {
            id,
            node_type: NodeType::Text,
        })
        .collect();
    ops.extend([
        Op::SetStyle {
            id: 2,
            patch: Box::new(StyleProps::default().with_rows(|rows| {
                rows.mask.set(StyleId::FontSize);
                rows.mask.set(StyleId::FontFamily);
                rows.written = rows.mask;
                rows.written.set(StyleId::LineHeight);
                rows.font_size = 34.0;
            })),
        },
        Op::SetProp {
            id: 2,
            prop: PropId::Text,
            value: "Run".into(),
        },
        children(1, &[2]),
        Op::AttachRoot { id: 1 },
    ]);
    k.apply(0, 0, &ops).unwrap();
    let run = k.node(2).unwrap().key;
    let pitch = |k: &Kernel| k.node(2).unwrap().text_style().used_line_height();
    assert_eq!(pitch(&k), Some(44.0));
    k.export(None).unwrap();

    k.set_root_font_size(19.0).unwrap();
    let receipt = k.apply(0, 1, &[]).unwrap();
    assert!(receipt.touched.contains(&run), "root size");
    assert_eq!(pitch(&k), Some(34.0 * 24.0 / 19.0));

    let family = StyleMask::of(StyleId::FontFamily);
    let receipt = k
        .apply(
            0,
            2,
            &[Op::SetStyle {
                id: 1,
                patch: Box::new(StyleProps::default().with_rows(|rows| {
                    rows.mask = family;
                    rows.written = family;
                    rows.font_family = 8;
                })),
            }],
        )
        .unwrap();
    assert!(receipt.touched.contains(&run), "outer family");
    assert_eq!(pitch(&k), None);

    let receipt = k
        .apply(
            0,
            3,
            &[Op::ClearStyle {
                id: 1,
                mask: family,
                written: false,
            }],
        )
        .unwrap();
    assert!(receipt.touched.contains(&run), "outer family cleared");
    assert_eq!(pitch(&k), Some(34.0 * 24.0 / 19.0));

    let receipt = k
        .apply(
            0,
            4,
            &[patch(1, &[(StyleId::FontSize, StyleValue::Number(19.0))])],
        )
        .unwrap();
    assert!(receipt.touched.contains(&run), "outer size");
    assert_eq!(pitch(&k), None);
}

#[test]
fn ios_style_ratios_resolve_to_exact_pitches_and_interpolate() {
    use exact_kernel::style::metrics::Column;
    use exact_kernel::style::relative::{text_style, text_style_leading};

    for (id, style) in TEXT_STYLES.iter().enumerate() {
        for ((&root, &size), &pitch) in TEXT_STYLE_BODIES
            .iter()
            .zip(style.sizes)
            .zip(style.ios_pitches)
        {
            let leading = text_style_leading(id as u8, Column::Ios, root);
            assert!(matches!(leading, LineHeight::Number(_)));
            assert_eq!(
                leading.resolve(size),
                Some(pitch),
                "{} at {root}",
                style.name
            );
        }
    }
    let footnote = text_style("-exact-footnote").unwrap();
    let leading = text_style_leading(footnote, Column::Ios, 18.0);
    assert_eq!(leading.resolve(14.0), Some(19.0));
    assert_eq!(leading.resolve(28.0), Some(38.0));
    let mac = text_style_leading(footnote, Column::Mac, 13.0);
    assert_eq!(mac.resolve(10.0), Some(13.0));
    assert_eq!(
        text_style_leading(footnote, Column::Web, 18.0),
        LineHeight::Normal
    );
}
