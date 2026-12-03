//! A `text` inside a paragraph is an inline box: its inline-axis padding,
//! border and margin take room in the line beside its text, before its first
//! run and after its last (CSS 2 §8.3, §10.3.1), as a `<span>`'s do in
//! Chrome (#389: a verse number's `padding-right` touched the next word).

use exact_kernel::{
    InlineEdges, Kernel, NodeType, Offer, Op, PropId, StyleId, StyleProps, StyleValue,
};

// The reference measurer at 16 px advances 9.6 px a glyph.
const ADVANCE: f32 = 9.6;

/// Rows as their author wrote them (`written`), which a right-to-left box
/// keeps on the side they name.
fn rows(rows: &[(StyleId, &str)]) -> Box<StyleProps> {
    let mut patch = StyleProps::default();
    for (row, value) in rows {
        patch
            .set_dynamic(*row, &StyleValue::Text((*value).into()))
            .unwrap();
        patch.written.set(*row);
    }
    Box::new(patch)
}

fn create(id: u32, node_type: NodeType) -> Op {
    Op::CreateView { id, node_type }
}

fn text(id: u32, text: &str) -> Op {
    Op::SetProp {
        id,
        prop: PropId::Text,
        value: text.into(),
    }
}

fn style(id: u32, style: &[(StyleId, &str)]) -> Op {
    Op::SetStyle {
        id,
        patch: rows(style),
    }
}

/// A paragraph (2) at its max-content width in a column: a box (3) holding
/// "1" (4) and "2" (5), then "The" (6). `outer` styles the box, `inner` the
/// "1" in it.
fn verse(outer: &[(StyleId, &str)], inner: &[(StyleId, &str)]) -> Kernel {
    verse_in(&[], "400px", outer, inner)
}

/// `verse` with `paragraph` styling the paragraph, in a column `width` wide.
fn verse_in(
    paragraph: &[(StyleId, &str)],
    width: &str,
    outer: &[(StyleId, &str)],
    inner: &[(StyleId, &str)],
) -> Kernel {
    let mut k = Kernel::with_monospace();
    let mut own = vec![(StyleId::FontSize, "16px")];
    own.extend_from_slice(paragraph);
    let ops = vec![
        create(1, NodeType::View),
        create(2, NodeType::Text),
        create(3, NodeType::Text),
        create(4, NodeType::Text),
        create(5, NodeType::Text),
        create(6, NodeType::Text),
        text(4, "1"),
        text(5, "2"),
        text(6, "The"),
        style(
            1,
            &[
                (StyleId::Width, width),
                (StyleId::Display, "flex"),
                (StyleId::FlexDirection, "column"),
                (StyleId::AlignItems, "flex-start"),
            ],
        ),
        style(2, &own),
        style(3, outer),
        style(4, inner),
        Op::SetChildren {
            id: 3,
            children: vec![4, 5],
        },
        Op::SetChildren {
            id: 2,
            children: vec![3, 6],
        },
        Op::SetChildren {
            id: 1,
            children: vec![2],
        },
        Op::AttachRoot { id: 1 },
    ];
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, Offer::definite(400.0, 600.0)).unwrap();
    k
}

fn edges(k: &Kernel) -> Vec<InlineEdges> {
    k.node(2)
        .unwrap()
        .text_runs()
        .iter()
        .map(|r| r.edges)
        .collect()
}

fn width(k: &Kernel) -> f32 {
    k.node(2).unwrap().frame.width
}

const NONE: InlineEdges = InlineEdges {
    start: 0.0,
    end: 0.0,
};

#[test]
fn a_runs_padding_takes_room_beside_its_text() {
    let plain = verse(&[], &[]);
    assert_eq!(edges(&plain), [NONE; 3]);
    assert!((width(&plain) - 5.0 * ADVANCE).abs() < 1e-3);
    // The box's `padding-right` in its font's ems, after its last run.
    let k = verse(&[(StyleId::PaddingRight, "0.3em")], &[]);
    assert_eq!(
        edges(&k),
        [
            NONE,
            InlineEdges {
                start: 0.0,
                end: 4.8
            },
            NONE
        ]
    );
    assert!(
        (width(&k) - (5.0 * ADVANCE + 4.8)).abs() < 1e-3,
        "{}",
        width(&k)
    );
}

#[test]
fn a_boxs_start_goes_before_its_first_run_and_nested_boxes_add() {
    // The box's start before "1", its end after "2"; the "1"'s own box adds
    // its margin and border on both of its sides.
    let k = verse(
        &[(StyleId::PaddingLeft, "3px"), (StyleId::MarginRight, "2px")],
        &[
            (StyleId::MarginLeft, "1px"),
            (StyleId::BorderStyleRight, "solid"),
            (StyleId::BorderWidthRight, "2px"),
        ],
    );
    assert_eq!(
        edges(&k),
        [
            InlineEdges {
                start: 4.0,
                end: 2.0
            },
            InlineEdges {
                start: 0.0,
                end: 2.0
            },
            NONE
        ]
    );
    assert!(
        (width(&k) - (5.0 * ADVANCE + 8.0)).abs() < 1e-3,
        "{}",
        width(&k)
    );
    // A border with no style takes no room, as CSS's `none` has no width.
    let unstyled = verse(&[], &[(StyleId::BorderWidthRight, "2px")]);
    assert_eq!(edges(&unstyled), [NONE; 3]);
}

/// What a box's background covers beside its text: its padding and border,
/// and the room of the boxes inside it at its ends, never its own margin.
#[test]
fn a_boxs_background_reaches_its_padding_and_the_boxes_inside_it() {
    let k = verse(
        &[(StyleId::PaddingLeft, "3px"), (StyleId::MarginRight, "2px")],
        &[
            (StyleId::MarginLeft, "1px"),
            (StyleId::BorderStyleRight, "solid"),
            (StyleId::BorderWidthRight, "2px"),
        ],
    );
    let reach = |id| k.node(id).unwrap().inline_background_reach();
    // The box: its padding, and the "1"'s margin inside it at its start.
    assert_eq!(
        reach(3),
        InlineEdges {
            start: 4.0,
            end: 0.0
        }
    );
    // The "1": its border, not its margin.
    assert_eq!(
        reach(4),
        InlineEdges {
            start: 0.0,
            end: 2.0
        }
    );
    // No paragraph or run without a box has one.
    assert_eq!(reach(2), NONE);
    assert_eq!(reach(6), NONE);
}

/// Above and below its text a box's background covers its own padding and
/// border, and no more: its block padding moves no line (CSS 2 §10.6.1),
/// and the boxes inside it add none, as theirs stand out of it.
#[test]
fn a_boxs_background_reaches_its_block_padding_which_moves_no_line() {
    let plain = verse(&[], &[]);
    let k = verse(
        &[
            (StyleId::PaddingTop, "3px"),
            (StyleId::PaddingBottom, "12px"),
            (StyleId::BorderStyleTop, "solid"),
            (StyleId::BorderWidthTop, "2px"),
            // No style: no width.
            (StyleId::BorderWidthBottom, "4px"),
        ],
        &[(StyleId::PaddingTop, "0.5em")],
    );
    let reach = |id| k.node(id).unwrap().inline_background_block_reach();
    assert_eq!(reach(3), (5.0, 12.0));
    assert_eq!(reach(4), (8.0, 0.0));
    assert_eq!(reach(2), (0.0, 0.0));
    assert_eq!(reach(6), (0.0, 0.0));
    let height = |k: &Kernel| k.node(2).unwrap().frame.height;
    assert_eq!(height(&k), height(&plain));
    assert_eq!(width(&k), width(&plain));
}

/// Start and end are the paragraph's, in which hosts lay its runs out: in
/// a right-to-left paragraph a box's right side is its start, before its
/// first run; a box's own `direction` reorders nothing without
/// `unicode-bidi`, so in a left-to-right paragraph its right side is still
/// after its last run, as Chrome puts `<span dir=rtl style="padding-right:
/// 5px">12</span>The`'s gap between "2" and "The".
#[test]
fn its_sides_are_the_paragraphs_start_and_end() {
    let k = verse_in(
        &[(StyleId::Direction, "rtl")],
        "400px",
        &[(StyleId::PaddingRight, "5px")],
        &[],
    );
    assert_eq!(
        edges(&k)[0],
        InlineEdges {
            start: 5.0,
            end: 0.0
        }
    );
    let k = verse(
        &[(StyleId::Direction, "rtl"), (StyleId::PaddingRight, "5px")],
        &[],
    );
    assert_eq!(
        edges(&k),
        [
            NONE,
            InlineEdges {
                start: 0.0,
                end: 5.0
            },
            NONE
        ]
    );
}

/// A fitted paragraph's runs are at its scale (LLP 1116.001 D1.4), and the
/// room beside them with them: what a host measures is what it paints.
#[test]
fn a_fitted_paragraphs_room_is_at_its_scale() {
    let k = verse_in(
        &[(StyleId::Fit, "shrink"), (StyleId::WhiteSpace, "nowrap")],
        "10px",
        &[(StyleId::PaddingRight, "10px")],
        &[],
    );
    let node = k.node(2).unwrap();
    assert_eq!(node.fit_scale(), 0.5);
    assert_eq!(
        edges(&k)[1],
        InlineEdges {
            start: 0.0,
            end: 5.0
        }
    );
    assert_eq!(
        k.node(3).unwrap().inline_background_reach(),
        InlineEdges {
            start: 0.0,
            end: 5.0
        }
    );
}

#[test]
fn a_runs_padding_written_later_measures_its_paragraph_again() {
    let mut k = verse(&[], &[]);
    k.apply(1, 2, &[style(3, &[(StyleId::PaddingRight, "10px")])])
        .unwrap();
    k.compute_layout(1, Offer::definite(400.0, 600.0)).unwrap();
    assert!(
        (width(&k) - (5.0 * ADVANCE + 10.0)).abs() < 1e-3,
        "{}",
        width(&k)
    );
}

/// `box-decoration-break: clone` (CSS Fragmentation 3 §5.1, LLP 1093 §5):
/// each run inside a cloned box carries its enclosing cloned edges, and
/// `join_start`/`join_end` carry only the ancestors that continue across a
/// run boundary. `inline_own_edges` separates painted padding+border from
/// layout-reserved padding+border+margin.
#[test]
fn cloned_inline_edges_track_own_and_continuing_ancestors() {
    let k = verse(
        &[
            (StyleId::BoxDecorationBreak, "clone"),
            (StyleId::PaddingLeft, "10px"),
            (StyleId::PaddingRight, "6px"),
            (StyleId::MarginLeft, "4px"),
            (StyleId::BorderStyleRight, "solid"),
            (StyleId::BorderWidthRight, "2px"),
        ],
        &[
            (StyleId::PaddingLeft, "3px"),
            (StyleId::PaddingRight, "5px"),
        ],
    );
    let runs = k.node(2).unwrap().text_runs();
    // Run 0 is `"1"` inside outer(clone: start=14, end=8) > inner(slice: start=3, end=5).
    // Run 1 is `"The"` directly inside outer(clone). Run 2 is `"."` outside both.
    assert_eq!(
        runs[0].clone_edges,
        exact_kernel::InlineCloneEdges {
            start: 14.0,
            end: 8.0,
            join_start: 0.0,
            join_end: 8.0,
        }
    );
    assert_eq!(
        runs[1].clone_edges,
        exact_kernel::InlineCloneEdges {
            start: 14.0,
            end: 8.0,
            join_start: 14.0,
            join_end: 0.0,
        }
    );
    assert_eq!(runs[2].clone_edges, Default::default());
    // Outer's own edges split painted inside (pad+border) from total (+margin).
    assert_eq!(
        k.node(3).unwrap().inline_own_edges(),
        (
            InlineEdges {
                start: 10.0,
                end: 8.0
            },
            InlineEdges {
                start: 14.0,
                end: 8.0
            },
        )
    );
}

/// Wrapping a `box-decoration-break: clone` span reserves cloned start and
/// end room on every fragment, including in `min-content`, and toggling the
/// property remeasures the paragraph.
#[test]
fn cloned_inline_box_reserves_edges_at_line_wraps_and_min_content() {
    use exact_kernel::{AxisOffer, MonospaceMeasurer, TextMeasureRequest, TextMeasurer};
    let make = |body: &str, width: &str| {
        let mut k = Kernel::with_monospace();
        k.apply(
            0,
            1,
            &[
                create(1, NodeType::View),
                create(2, NodeType::Text),
                create(3, NodeType::Text),
                text(3, body),
                style(1, &[(StyleId::Width, width)]),
                style(2, &[(StyleId::FontSize, "10px"), (StyleId::Width, width)]),
                style(
                    3,
                    &[
                        (StyleId::PaddingLeft, "10px"),
                        (StyleId::PaddingRight, "10px"),
                    ],
                ),
                Op::SetChildren {
                    id: 2,
                    children: vec![3],
                },
                Op::SetChildren {
                    id: 1,
                    children: vec![2],
                },
                Op::AttachRoot { id: 1 },
            ],
        )
        .unwrap();
        k.compute_layout(1, Offer::definite(400.0, 600.0)).unwrap();
        k
    };
    let min_width = |k: &Kernel| {
        let node = k.node(2).unwrap();
        let paragraph = node.paragraph();
        let runs = node.text_runs();
        MonospaceMeasurer::default()
            .measure(&TextMeasureRequest {
                paragraph,
                runs: &runs,
                width: AxisOffer::MinContent,
                height: AxisOffer::MaxContent,
                exclusions: &[],
                atoms: Default::default(),
            })
            .width
    };

    // At 10px font, glyph advance = 6px. "aaaa" = 24px, space = 6px, "bbbb" = 24px.
    // Slice min-content: 10 + 24 = 34px.
    let mut k = make("aaaa bbbb", "60px");
    let slice_min = min_width(&k);
    assert!((slice_min - 34.0).abs() < 1e-3, "slice min={slice_min}");

    // Clone min-content: 10 + 24 + 10 = 44px.
    k.apply(1, 2, &[style(3, &[(StyleId::BoxDecorationBreak, "clone")])])
        .unwrap();
    k.compute_layout(1, Offer::definite(400.0, 600.0)).unwrap();
    let clone_min = min_width(&k);
    assert!((clone_min - 44.0).abs() < 1e-3, "clone min={clone_min}");

    // At 46px width with "aa bb cc": under slice, line 1 fits "aa bb"
    // (10 + 12 + 6 + 12 = 40 <= 46) -> 2 lines; under clone, line 1 needs
    // +10 end room (50 > 46) -> wraps earlier to 3 lines and grows height.
    let mut k2 = make("aa bb cc", "46px");
    let h_slice = k2.node(2).unwrap().frame.height;
    k2.apply(1, 2, &[style(3, &[(StyleId::BoxDecorationBreak, "clone")])])
        .unwrap();
    k2.compute_layout(1, Offer::definite(400.0, 600.0)).unwrap();
    let h_clone = k2.node(2).unwrap().frame.height;
    assert!(h_clone > h_slice, "slice={h_slice} clone={h_clone}");
}
