//! The Mac's menu geometry (LLP 1021 D4). The metrics column is process-wide.
use exact_kernel::style::metrics::{self, Column};
use exact_kernel::{
    ButtonMeasure, ButtonMeasureRequest, Dimension, Frame, Kernel, MonospaceMeasurer, NodeType,
    Offer, Op, PropId, PropValue, StyleId, StyleMask, StyleProps, StyleValue, TextMeasureRequest,
    TextMeasurer, TextMetrics, ViewId,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

const BUTTONS: [ViewId; 11] = [3, 5, 6, 7, 8, 9, 10, 13, 15, 16, 17];
const MENU_ROWS: &[ViewId] = &[3, 5, 6, 10, 15, 16, 17];
const MENU_CHILDREN: &[ViewId] = &[3, 4, 5, 6, 7, 8, 9, 11, 14, 15, 16, 17];

fn prop(id: ViewId, prop: PropId, value: &str) -> Op {
    Op::SetProp {
        id,
        prop,
        value: PropValue::Str(value.into()),
    }
}

/// `rows` as their author wrote them.
fn written(id: ViewId, rows: &[(StyleId, f64)]) -> Op {
    let mut patch = StyleProps::default();
    for (row, value) in rows {
        patch
            .set_dynamic(*row, &StyleValue::Number(*value))
            .unwrap();
    }
    patch.written = patch.mask;
    Op::SetStyle {
        id,
        patch: Box::new(patch),
    }
}

fn a_menu_is_inset_as_an_nsmenu_where_its_author_wrote_no_padding() {
    let mut k = Kernel::with_monospace();
    let mut ops: Vec<Op> = (1..=3)
        .map(|id| Op::CreateView {
            id,
            node_type: NodeType::View,
        })
        .collect();
    ops.extend([
        prop(2, PropId::Popover, "auto"),
        written(3, &[(StyleId::Width, 100.), (StyleId::Height, 24.)]),
        Op::SetChildren {
            id: 1,
            children: vec![2],
        },
        Op::SetChildren {
            id: 2,
            children: vec![3],
        },
        Op::AttachRoot { id: 1 },
    ]);
    k.apply(0, 1, &ops).unwrap();
    let padding = |k: &mut Kernel| {
        k.compute_layout(1, Offer::definite(480., 640.)).unwrap();
        k.resolved_padding(k.node(2).unwrap().key).unwrap()
    };
    assert_eq!(
        padding(&mut k),
        (0., 0., 0., 0.),
        "a popover that is no menu"
    );

    k.apply(0, 2, &[prop(2, PropId::AccessibilityRole, "menu")])
        .unwrap();
    assert_eq!(padding(&mut k), (5., 5., 5., 5.), "an NSMenu's inset");
    let row = k.node(3).unwrap().frame;
    let menu = k.node(2).unwrap().frame;
    assert_eq!((row.x - menu.x, row.y - menu.y), (5., 5.));
    assert_eq!(
        (menu.width, menu.height),
        (110., 34.),
        "the menu's box holds the inset"
    );

    k.apply(0, 3, &[written(2, &[(StyleId::PaddingLeft, 0.)])])
        .unwrap();
    assert_eq!(
        padding(&mut k),
        (0., 5., 5., 5.),
        "the left side, which its author wrote, is theirs"
    );
    k.apply(
        0,
        4,
        &[Op::ClearStyle {
            id: 2,
            mask: StyleMask::of(StyleId::PaddingLeft),
            written: false,
        }],
    )
    .unwrap();
    assert_eq!(padding(&mut k), (5., 5., 5., 5.));

    k.apply(0, 5, &[prop(2, PropId::AccessibilityRole, "dialog")])
        .unwrap();
    assert_eq!(padding(&mut k), (0., 0., 0., 0.), "no menu, no inset");
}

#[derive(Default)]
struct Measure {
    requests: Rc<RefCell<BTreeMap<ViewId, RowRequest>>>,
}

#[derive(Debug, PartialEq)]
struct RowRequest {
    menu: bool,
    left: f32,
    right: f32,
}

impl TextMeasurer for Measure {
    fn measure(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
        MonospaceMeasurer::default().measure(request)
    }

    fn button_measure(&mut self, request: &ButtonMeasureRequest) -> Option<ButtonMeasure> {
        let points = |side: &Dimension| match side {
            Dimension::Points(n) => *n,
            _ => panic!("unresolved padding"),
        };
        let id = request.face.label.as_deref().unwrap().parse().unwrap();
        let input = RowRequest {
            menu: request.style.mac_menu_row,
            left: points(&request.style.button.padding_left),
            right: points(&request.style.button.padding_right),
        };
        // Make the laid-out width distinguish each input, not just the sum of both insets.
        let answer = ButtonMeasure {
            width: (if input.menu { 38. } else { 30. }) + input.left + 2. * input.right,
            height: 16.,
            provisional: false,
        };
        self.requests.borrow_mut().insert(id, input);
        Some(answer)
    }
}

fn children(id: ViewId, children: &[ViewId]) -> Op {
    Op::SetChildren {
        id,
        children: children.to_vec(),
    }
}

fn clear(id: ViewId, prop: PropId) -> Op {
    Op::ClearProp { id, prop }
}

fn menu_rows_fixture(k: &mut Kernel) {
    use StyleId::*;
    let mut ops: Vec<_> = (1..=17)
        .map(|id| Op::CreateView {
            id,
            node_type: match id {
                id if BUTTONS.contains(&id) => NodeType::Control,
                14 => NodeType::Pressable,
                _ => NodeType::View,
            },
        })
        .collect();
    let mut intrinsic = StyleProps::default();
    intrinsic
        .set_dynamic(Width, &StyleValue::Text("max-content".into()))
        .unwrap();
    intrinsic.written = intrinsic.mask;
    for id in BUTTONS {
        ops.extend([
            prop(id, PropId::Type, "button"),
            prop(id, PropId::AccessibilityLabel, &id.to_string()),
            Op::SetStyle {
                id,
                patch: Box::new(intrinsic.clone()),
            },
        ]);
    }
    let mut rule = StyleProps::default();
    for (id, value) in [
        (BorderStyleTop, "solid"),
        (BorderWidthTop, "-exact-hairline"),
    ] {
        rule.set_dynamic(id, &StyleValue::Text(value.into()))
            .unwrap();
    }
    ops.extend([
        prop(2, PropId::Popover, "auto"),
        prop(4, PropId::SemanticTag, "hr"),
        Op::SetStyle {
            id: 4,
            patch: Box::new(rule),
        },
        written(5, &[(PaddingLeft, 20.), (Height, 40.)]),
        written(6, &[(MinHeight, 18.)]),
        written(15, &[(MaxHeight, 18.)]),
        written(16, &[(MaxHeight, 40.)]),
        // Its author wrote every row the menu would give it: only its face changes.
        written(17, &[(PaddingLeft, 6.), (PaddingRight, 7.), (Height, 30.)]),
        prop(7, PropId::ButtonStyle, "bordered"),
        prop(8, PropId::Popover, "auto"),
        Op::SetProp {
            id: 9,
            prop: PropId::ContextPreview,
            value: PropValue::Bool(true),
        },
        prop(11, PropId::AccessibilityRole, "group"),
        children(1, &[2, 12]),
        children(2, MENU_CHILDREN),
        children(11, &[10]),
        children(12, &[13]),
        Op::AttachRoot { id: 1 },
    ]);
    k.set_display_scale(2.).unwrap();
    k.apply(0, 1, &ops).unwrap();
}

fn frame(k: &Kernel, id: ViewId) -> Frame {
    k.node(id).unwrap().frame
}

fn assert_buttons(
    k: &Kernel,
    requests: &BTreeMap<ViewId, RowRequest>,
    rows: &[ViewId],
    step: &str,
) {
    for id in BUTTONS {
        let menu = rows.contains(&id);
        let (left, right) = match (id, menu) {
            (5, true) => (20., 11.),
            (5, false) => (20., 0.),
            (17, _) => (6., 7.),
            (_, true) => (11., 11.),
            _ => (0., 0.),
        };
        assert_eq!(
            requests.get(&id),
            Some(&RowRequest { menu, left, right }),
            "{step}, button {id}: last measurement request"
        );
        assert_eq!(
            k.resolved_padding(k.node(id).unwrap().key).unwrap(),
            (left, 0., right, 0.),
            "{step}, button {id}: padding"
        );
        let width = match (id, menu) {
            (5, true) => 80.,
            (5, false) => 50.,
            (17, true) => 58.,
            (17, false) => 50.,
            (_, true) => 71.,
            _ => 30.,
        };
        let height = match (id, menu) {
            (5, _) => 40.,
            (17, _) => 30.,
            (6, _) | (15, true) => 18.,
            (_, true) => 24.,
            _ => 16.,
        };
        let box_ = frame(k, id);
        assert_eq!(
            (box_.width, box_.height),
            (width, height),
            "{step}, button {id}: box"
        );
    }
}

#[test]
fn mac_menu_geometry_follows_authorship_and_retained_structure() {
    for column in [
        Column::Web,
        Column::Ios,
        Column::Neutral,
        Column::Material,
        Column::Terminal,
        Column::Mac,
    ] {
        metrics::set_column(column);
        let measure = Measure::default();
        let requests = measure.requests.clone();
        let mut k = Kernel::new(Box::new(measure));
        menu_rows_fixture(&mut k);
        let layout = |k: &mut Kernel, rows: &[ViewId], step: &str| {
            k.compute_layout(1, Offer::definite(480., 640.)).unwrap();
            if column == Column::Mac {
                assert_buttons(k, &requests.borrow(), rows, step);
            } else {
                assert!(
                    requests.borrow().values().all(|request| !request.menu),
                    "{column:?}"
                );
                assert_eq!(
                    k.resolved_padding(k.node(3).unwrap().key).unwrap(),
                    (0., 0., 0., 0.),
                    "{column:?}"
                );
                assert_eq!(frame(k, 3).height, 16., "{column:?}");
            }
        };
        let margins = |k: &Kernel| k.resolved_margins(k.node(4).unwrap().key).unwrap();
        let role = || prop(2, PropId::AccessibilityRole, "menu");
        layout(&mut k, &[], "before the menu role");
        let before = margins(&k);
        k.apply(0, 2, &[role()]).unwrap();
        if column != Column::Mac {
            layout(&mut k, &[], "menu role on a non-Mac host");
            assert_eq!(margins(&k), before, "{column:?}");
            continue;
        }
        layout(&mut k, MENU_ROWS, "menu role");
        assert_eq!(
            k.resolved_padding(k.node(14).unwrap().key).unwrap(),
            (0., 0., 0., 0.),
            "a custom pressable is not a native menu row"
        );
        assert_eq!(margins(&k), [5., 11., 5.5, 11.]);
        assert_eq!(frame(&k, 4).height, 0.5);

        let mut revision = 2;
        let mut update = |k: &mut Kernel, op, rows: &[ViewId], step: &str| {
            revision += 1;
            k.apply(0, revision, &[op]).unwrap();
            layout(k, rows, step);
        };
        update(
            &mut k,
            children(12, &[13, 3, 11]),
            &[5, 6, 15, 16, 17],
            "row and section moved out",
        );
        update(
            &mut k,
            children(2, MENU_CHILDREN),
            MENU_ROWS,
            "row and section moved back",
        );
        update(
            &mut k,
            clear(2, PropId::Popover),
            &[],
            "menu popover cleared",
        );
        assert_eq!(margins(&k), before);
        update(
            &mut k,
            prop(2, PropId::Popover, "auto"),
            MENU_ROWS,
            "menu popover restored",
        );
        let mut toggles = vec![(
            11,
            PropId::AccessibilityRole,
            PropValue::Str("group".into()),
        )];
        for id in [3, 17] {
            toggles.extend([
                (id, PropId::ButtonStyle, PropValue::Str("bordered".into())),
                (id, PropId::ContextPreview, PropValue::Bool(true)),
                (id, PropId::Popover, PropValue::Str("auto".into())),
            ]);
        }
        for (id, key, value) in toggles {
            let set = Op::SetProp {
                id,
                prop: key,
                value,
            };
            let clear = clear(id, key);
            // The section's role makes its child a row; a row's own prop unmakes it.
            let (gone, exclude, restore) = if id == 11 {
                (10, clear, set)
            } else {
                (id, set, clear)
            };
            let others: Vec<ViewId> = MENU_ROWS.iter().copied().filter(|r| *r != gone).collect();
            update(
                &mut k,
                exclude,
                &others,
                &format!("{key:?} on {id} excludes its row"),
            );
            update(
                &mut k,
                restore,
                MENU_ROWS,
                &format!("{key:?} on {id} restores its row"),
            );
        }
        update(
            &mut k,
            written(4, &[(StyleId::BorderWidthTop, 14.)]),
            MENU_ROWS,
            "thick separator",
        );
        assert_eq!(margins(&k), [0., 11., 0., 11.]);
        let (above, line, below) = (frame(&k, 3), frame(&k, 4), frame(&k, 5));
        assert_eq!(line.height, 14.);
        assert_eq!(above.y + above.height, line.y);
        assert_eq!(line.y + line.height, below.y);
        let mut both = StyleProps::default();
        both.set_dynamic(
            StyleId::BorderStyleBottom,
            &StyleValue::Text("solid".into()),
        )
        .unwrap();
        for (row, width) in [
            (StyleId::BorderWidthTop, 1.),
            (StyleId::BorderWidthBottom, 2.),
        ] {
            both.set_dynamic(row, &StyleValue::Number(width)).unwrap();
        }
        both.written = both.mask;
        update(
            &mut k,
            Op::SetStyle {
                id: 4,
                patch: Box::new(both),
            },
            MENU_ROWS,
            "a rule with a line above and below",
        );
        assert_eq!(frame(&k, 4).height, 3.);
        assert_eq!(margins(&k), [4., 11., 4., 11.]);
        update(
            &mut k,
            Op::ClearProp {
                id: 2,
                prop: PropId::AccessibilityRole,
            },
            &[],
            "menu role cleared",
        );
        assert_eq!(margins(&k), before);
    }
    a_menu_is_inset_as_an_nsmenu_where_its_author_wrote_no_padding();
}
