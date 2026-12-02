//! A group iOS draws as its segmented control has the control's size in the
//! layout that places it, before its host reports it (`segment_size`), so the
//! report owes no layout. The column is process-wide, so the cases share one
//! test.
use exact_kernel::style::metrics::{self, Column};
use exact_kernel::{
    Kernel, NodeType, Offer, Op, PropId, PropValue, StyleId, StyleProps, StyleValue,
};

fn prop(id: u32, prop: PropId, value: impl Into<PropValue>) -> Op {
    Op::SetProp {
        id,
        prop,
        value: value.into(),
    }
}

fn style(id: u32, rows: &[(StyleId, &str)]) -> Op {
    let mut patch = StyleProps::default();
    for &(row, value) in rows {
        let value = value
            .parse::<f64>()
            .map_or_else(|_| StyleValue::Text(value.into()), StyleValue::Number);
        patch.set_dynamic(row, &value).unwrap();
    }
    patch.written = patch.mask;
    Op::SetStyle {
        id,
        patch: Box::new(patch),
    }
}

/// A column (1) holding a group (2) of the role `role` whose two buttons (3,
/// 4) each hold `faces[i]`: a word, or an image when `None`; `rows` styles
/// the group.
fn group(role: &str, faces: [Option<&str>; 2], rows: &[(StyleId, &str)]) -> Kernel {
    let member = if role == "tablist" { "tab" } else { "radio" };
    let mut k = Kernel::with_monospace();
    let mut ops: Vec<Op> = [(1, NodeType::View), (2, NodeType::View)]
        .into_iter()
        .chain([(3, NodeType::Pressable), (4, NodeType::Pressable)])
        .chain(faces.iter().enumerate().map(|(i, face)| {
            let kind = if face.is_some() {
                NodeType::Text
            } else {
                NodeType::Image
            };
            (5 + i as u32, kind)
        }))
        .map(|(id, node_type)| Op::CreateView { id, node_type })
        .collect();
    ops.extend([
        prop(2, PropId::AccessibilityRole, role),
        prop(3, PropId::AccessibilityRole, member),
        prop(4, PropId::AccessibilityRole, member),
    ]);
    for (i, face) in faces.iter().enumerate() {
        if let Some(word) = face {
            ops.push(prop(5 + i as u32, PropId::Text, *word));
        }
    }
    ops.extend([
        style(
            1,
            &[
                (StyleId::Display, "flex"),
                (StyleId::FlexDirection, "column"),
            ],
        ),
        style(2, &[(StyleId::Display, "flex")]),
        Op::SetChildren {
            id: 3,
            children: vec![5],
        },
        Op::SetChildren {
            id: 4,
            children: vec![6],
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
    ]);
    if !rows.is_empty() {
        ops.push(style(2, rows));
    }
    k.apply(0, 1, &ops).unwrap();
    k
}

fn height(k: &mut Kernel) -> f32 {
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    k.node(2).unwrap().frame.height
}

#[test]
fn a_group_ios_draws_as_its_segmented_control_has_its_height_before_any_report() {
    metrics::set_column(Column::Ios);
    let words = [Some("Reading"), Some("Finished")];
    // The tabs' words alone are shorter than UIKit's control
    let words_alone = {
        let mut k = group("tablist", words, &[(StyleId::Appearance, "none")]);
        height(&mut k)
    };
    assert!(words_alone < 31.0, "{words_alone}");

    let mut k = group("tablist", words, &[]);
    assert_eq!(
        height(&mut k),
        31.0,
        "the control's height in the first layout"
    );
    assert!(
        !k.set_intrinsic_size(2, Some((1.0, 31.0))).unwrap(),
        "the host's report of that height owes no layout"
    );
    assert_eq!(height(&mut k), 31.0);

    let mut k = group("tablist", words, &[]);
    assert!(
        k.set_intrinsic_size(2, None).unwrap(),
        "a host that does not draw the control withdraws its height"
    );
    assert_eq!(height(&mut k), words_alone);

    let mut k = group("radiogroup", words, &[]);
    assert_eq!(height(&mut k), 31.0, "a radio group is the same control");
    assert!(
        k.set_intrinsic_size(2, Some((1.0, 40.0))).unwrap(),
        "another height is the host's"
    );
    assert_eq!(height(&mut k), 40.0);

    let mut large = group("tablist", words, &[(StyleId::ControlSize, "large")]);
    assert_eq!(height(&mut large), 48.0, "-exact-control-size: large");
    let padded = &[
        (StyleId::BoxSizing, "border-box"),
        (StyleId::PaddingTop, "4px"),
        (StyleId::PaddingBottom, "6px"),
    ];
    let mut padded = group("tablist", words, padded);
    assert_eq!(
        height(&mut padded),
        41.0,
        "a border-box group holds its padding"
    );

    // Groups iOS keeps as authored or whose segments decide the control's height
    for mut kept in [
        group("tablist", words, &[(StyleId::Appearance, "none")]),
        group("tablist", [Some("Reading"), None], &[]),
        {
            let mut k = group("tablist", words, &[]);
            k.apply(
                0,
                2,
                &[prop(2, PropId::AccessibilityOrientation, "vertical")],
            )
            .unwrap();
            k
        },
        {
            let mut k = group("tablist", words, &[]);
            k.apply(
                0,
                2,
                &[Op::SetChildren {
                    id: 2,
                    children: vec![3],
                }],
            )
            .unwrap();
            k
        },
    ] {
        assert!(height(&mut kept) < 31.0);
    }

    metrics::set_column(Column::Web);
    let mut web = group("tablist", words, &[]);
    assert_eq!(
        height(&mut web),
        words_alone,
        "the web draws the authored tabs"
    );
}
