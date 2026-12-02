//! A tablist or radio group an Apple host draws as its own segmented control
//! has, in the layout that places it, the size the host's measurer gives for
//! its segments (`Kernel::measure_segments`), so the host's report of its
//! control owes no layout; from that report on, the report stands. The
//! column is process-wide, so the cases share one test.
use exact_kernel::style::metrics::{self, Column};
use exact_kernel::{
    ControlSize, HostCover, Kernel, MonospaceMeasurer, NodeType, Offer, Op, PropId, PropValue,
    SegmentFace, SegmentedRequest, StyleId, StyleProps, StyleValue, TextMeasureRequest,
    TextMeasurer, TextMetrics,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The reference measurer, and a segmented control 31 points tall (48 at
/// `large`) and a point taller for each measuring revision; its narrowest
/// width 1, or on the Mac 10 points a letter and 20 a symbol; with every
/// request it was asked.
struct Segments {
    text: MonospaceMeasurer,
    asked: Rc<RefCell<Vec<SegmentedRequest>>>,
    revision: Rc<Cell<u64>>,
}

impl TextMeasurer for Segments {
    fn measure_revision(&self) -> u64 {
        self.revision.get()
    }
    fn measure(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
        self.text.measure(request)
    }
    fn segmented_size(&mut self, request: &SegmentedRequest) -> Option<(f32, f32)> {
        self.asked.borrow_mut().push(request.clone());
        let base = if request.control_size == ControlSize::Large {
            48.0
        } else {
            31.0
        };
        let width = (request.segments.iter())
            .map(|segment| match segment {
                SegmentFace::Title(title) => 10.0 * title.len() as f32,
                _ => 20.0,
            })
            .sum::<f32>();
        let width = if metrics::column() == Column::Mac {
            width
        } else {
            1.0
        };
        Some((width, base + self.revision.get() as f32))
    }
}

/// One tab or radio's content: words, a picture, a native button's symbol,
/// or a symbol over words.
#[derive(Clone, Copy)]
enum Member {
    Words(&'static str),
    Picture,
    NativeSymbol,
    SymbolOverWords(&'static str),
}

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

fn create(id: u32, node_type: NodeType) -> Op {
    Op::CreateView { id, node_type }
}

type Asked = Rc<RefCell<Vec<SegmentedRequest>>>;

/// A column (1) holding a group (2) of `role` whose buttons are 10, 11, …,
/// each holding `members[i]` from 20 + 10i on, each handling a press;
/// `rows` styles the group.
fn group(
    role: &str,
    members: &[Member],
    rows: &[(StyleId, &str)],
) -> (Kernel, Asked, Rc<Cell<u64>>) {
    build(NodeType::View, role, members, rows, true)
}

/// [`group`] of a box of `kind`, its buttons handling a press only where
/// `presses`.
fn build(
    kind: NodeType,
    role: &str,
    members: &[Member],
    rows: &[(StyleId, &str)],
    presses: bool,
) -> (Kernel, Asked, Rc<Cell<u64>>) {
    let member = if role == "tablist" { "tab" } else { "radio" };
    let (asked, revision) = (Asked::default(), Rc::new(Cell::new(0)));
    let measurer = Segments {
        text: MonospaceMeasurer::default(),
        asked: asked.clone(),
        revision: revision.clone(),
    };
    let mut k = Kernel::new(Box::new(measurer));
    let mut ops = vec![
        create(1, NodeType::View),
        create(2, kind),
        prop(2, PropId::AccessibilityRole, role),
        style(
            1,
            &[
                (StyleId::Display, "flex"),
                (StyleId::FlexDirection, "column"),
            ],
        ),
        style(2, &[(StyleId::Display, "flex")]),
    ];
    let mut buttons = Vec::new();
    for (i, content) in members.iter().enumerate() {
        let (button, inner) = (10 + i as u32, 20 + 10 * i as u32);
        buttons.push(button);
        let native = matches!(content, Member::NativeSymbol);
        ops.push(create(
            button,
            if native {
                NodeType::Control
            } else {
                NodeType::Pressable
            },
        ));
        if native {
            ops.push(prop(button, PropId::Type, "button"));
        }
        ops.push(prop(button, PropId::AccessibilityRole, member));
        let children = match *content {
            Member::Words(words) => {
                ops.extend([
                    create(inner, NodeType::Text),
                    prop(inner, PropId::Text, words),
                ]);
                vec![inner]
            }
            Member::Picture => {
                ops.extend([
                    create(inner, NodeType::Image),
                    prop(inner, PropId::ImageSource, "picture.png"),
                ]);
                vec![inner]
            }
            Member::NativeSymbol => {
                ops.extend([
                    create(inner, NodeType::Image),
                    prop(inner, PropId::ImageSource, "symbol:star"),
                ]);
                vec![inner]
            }
            Member::SymbolOverWords(words) => {
                ops.extend([
                    create(inner, NodeType::Image),
                    prop(inner, PropId::ImageSource, "symbol:star"),
                    create(inner + 1, NodeType::Text),
                    prop(inner + 1, PropId::Text, words),
                ]);
                vec![inner, inner + 1]
            }
        };
        ops.push(Op::SetChildren {
            id: button,
            children,
        });
    }
    ops.extend([
        Op::SetChildren {
            id: 2,
            children: buttons.clone(),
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
    if presses {
        k.set_presses(&buttons);
    }
    (k, asked, revision)
}

fn height(k: &mut Kernel) -> f32 {
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    k.node(2).unwrap().frame.height
}

fn width(k: &mut Kernel) -> f32 {
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    k.node(2).unwrap().frame.width
}

fn titles(words: &[&str]) -> Vec<SegmentFace> {
    words
        .iter()
        .map(|w| SegmentFace::Title(w.to_string()))
        .collect()
}

const WORDS: [Member; 2] = [Member::Words("Reading"), Member::Words("Finished")];

#[test]
fn a_segmented_control_has_its_hosts_measured_size_until_its_host_reports() {
    metrics::set_column(Column::Ios);
    let words_alone = {
        let (mut k, asked, _) = group("tablist", &WORDS, &[(StyleId::Appearance, "none")]);
        let h = height(&mut k);
        assert!(
            asked.borrow().is_empty(),
            "authored tabs are not asked about"
        );
        h
    };
    assert!(words_alone < 31.0, "{words_alone}");

    // The control's size in the first layout; the host's report of it owes none, and stands from then on
    let (mut k, asked, revision) = group("tablist", &WORDS, &[]);
    assert_eq!(height(&mut k), 31.0);
    assert_eq!(
        *asked.borrow(),
        [SegmentedRequest {
            segments: titles(&["Reading", "Finished"]),
            control_size: ControlSize::Medium
        }]
    );
    assert!(!k.set_intrinsic_size(2, Some((1.0, 31.0))).unwrap());
    k.apply(0, 2, &[prop(20, PropId::Text, "Read")]).unwrap();
    revision.set(1);
    assert_eq!(height(&mut k), 31.0, "the report stands");
    assert_eq!(
        asked.borrow().len(),
        1,
        "a reported group is not asked about"
    );
    assert!(
        k.set_intrinsic_size(2, Some((1.0, 40.0))).unwrap(),
        "a new report lays out"
    );
    assert_eq!(height(&mut k), 40.0);

    // Asked again before its report when its segments or the measuring traits change
    let (mut k, asked, revision) = group("tablist", &WORDS, &[]);
    height(&mut k);
    k.apply(0, 2, &[prop(20, PropId::Text, "Read")]).unwrap();
    height(&mut k);
    assert_eq!(
        asked.borrow().last().unwrap().segments,
        titles(&["Read", "Finished"])
    );
    revision.set(1);
    assert_eq!(height(&mut k), 32.0);
    assert_eq!(asked.borrow().len(), 3);
    height(&mut k);
    assert_eq!(
        asked.borrow().len(),
        3,
        "a layout that changes neither asks nothing"
    );

    // Pictures and native buttons' symbols are segments on iOS; a large control is asked as large
    let pictures = [Member::Picture, Member::Picture];
    let (mut k, asked, _) = group("radiogroup", &pictures, &[]);
    assert_eq!(height(&mut k), 31.0, "a radio group is the same control");
    assert_eq!(
        asked.borrow()[0].segments,
        [SegmentFace::Picture, SegmentFace::Picture]
    );
    let symbols = [Member::NativeSymbol, Member::NativeSymbol];
    let (mut k, asked, _) = group("tablist", &symbols, &[(StyleId::ControlSize, "large")]);
    assert_eq!(height(&mut k), 48.0);
    assert_eq!(
        *asked.borrow(),
        [SegmentedRequest {
            segments: vec![
                SegmentFace::Symbol("star".into()),
                SegmentFace::Symbol("star".into())
            ],
            control_size: ControlSize::Large
        }]
    );

    // The control fills the group's content box, whatever box sizing layout gives the group: a border-box
    // group holds its padding and border, a safe-area reservation and a percentage of padding around it, and
    // its host's report of the control alone owes no layout
    let padded = [
        (StyleId::BoxSizing, "border-box"),
        (StyleId::PaddingTop, "4px"),
        (StyleId::PaddingBottom, "6px"),
        (StyleId::PaddingLeft, "8px"),
        (StyleId::BorderWidthBottom, "2px"),
        (StyleId::BorderStyleBottom, "solid"),
    ];
    let (mut k, _, _) = group("tablist", &WORDS, &padded);
    assert_eq!(height(&mut k), 31.0 + 4.0 + 6.0 + 2.0);
    assert!(!k.set_intrinsic_size(2, Some((1.0, 31.0))).unwrap());
    let reserved = [
        (StyleId::BoxSizing, "border-box"),
        (StyleId::SafeAreaPaddingTop, "12px"),
        (StyleId::ControlSize, "large"),
    ];
    let (mut k, _, _) = group("tablist", &WORDS, &reserved);
    assert_eq!(height(&mut k), 48.0 + 12.0);
    let resolved = [
        (StyleId::BoxSizing, "border-box"),
        (StyleId::PaddingTop, "10%"),
    ];
    let (mut k, _, _) = group("tablist", &WORDS, &resolved);
    let (mut authored, _, _) = group(
        "tablist",
        &WORDS,
        &[resolved[0], resolved[1], (StyleId::Appearance, "none")],
    );
    let padding = height(&mut authored) - words_alone;
    assert!(padding > 0.0);
    assert_eq!(
        height(&mut k),
        31.0 + padding,
        "the padding as layout resolves it"
    );
    // A border-box group whose style reads its box sizing adds its padding lengths
    let sized = [
        (StyleId::BoxSizing, "border-box"),
        (StyleId::PaddingTop, "5px"),
        (StyleId::MaxHeight, "400px"),
    ];
    let (mut k, _, _) = group("tablist", &WORDS, &sized);
    assert_eq!(height(&mut k), 31.0 + 5.0);
    // An iOS tab bar fills its whole box: its host reports its height less the padding it spans
    let bar = [
        Member::SymbolOverWords("Home"),
        Member::SymbolOverWords("Saved"),
    ];
    let (mut k, asked, _) = group(
        "tablist",
        &bar,
        &[
            (StyleId::BoxSizing, "border-box"),
            (StyleId::PaddingTop, "10px"),
        ],
    );
    let tabs_alone = height(&mut k);
    assert!(
        asked.borrow().is_empty(),
        "a symbol over its words is no segment"
    );
    assert!(k.set_intrinsic_size(2, Some((1.0, 39.0))).unwrap());
    assert_eq!(height(&mut k), 49.0);
    // A bar no taller than the padding it spans leaves the content box no least size
    assert!(k.set_intrinsic_size(2, Some((1.0, 0.0))).unwrap());
    assert_eq!(height(&mut k), tabs_alone);
    // A border-box radio group with a percentage of padding and a size of its own: the control's height in its
    // content box
    let sized = [
        (StyleId::BoxSizing, "border-box"),
        (StyleId::Width, "100%"),
        (StyleId::PaddingTop, "10%"),
    ];
    let (mut k, _, _) = group("radiogroup", &WORDS, &sized);
    let (mut authored, _, _) = group(
        "radiogroup",
        &WORDS,
        &[sized[0], sized[1], sized[2], (StyleId::Appearance, "none")],
    );
    let padding = height(&mut authored) - words_alone;
    assert_eq!(height(&mut k), 31.0 + padding);

    // No size of the control where its host draws none
    let (mut k, _, _) = group("tablist", &WORDS, &[]);
    height(&mut k);
    assert!(
        k.set_intrinsic_size(2, None).unwrap(),
        "a host that does not draw the control withdraws its size"
    );
    assert_eq!(height(&mut k), words_alone);
    let (mut k, _, _) = group("tablist", &WORDS, &[]);
    height(&mut k);
    k.set_host_cover(2, Some(HostCover::Whole)).unwrap();
    assert!(
        !k.set_intrinsic_size(2, None).unwrap(),
        "a group its host replaces whole takes no space: no size of it owes no layout"
    );

    // A group under a box its host replaced is not asked about until it is placed again
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    k.set_host_cover(1, Some(HostCover::Whole)).unwrap();
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    assert!(asked.borrow().is_empty());
    k.set_host_cover(1, None).unwrap();
    assert_eq!(height(&mut k), 31.0);

    // A group that leaves the role leaves its control's size. Its host's report stays through a role cleared and
    // restored in one commit, which its host sees as no change, and goes with a commit that ends with the group out
    // of the role, as its host forgets it too: it is asked about as new when it is a group again
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    height(&mut k);
    k.set_intrinsic_size(2, Some((1.0, 40.0))).unwrap();
    k.apply(
        0,
        2,
        &[
            prop(2, PropId::AccessibilityRole, "group"),
            prop(2, PropId::AccessibilityRole, "tablist"),
        ],
    )
    .unwrap();
    assert_eq!(height(&mut k), 40.0, "the report stands");
    assert_eq!(asked.borrow().len(), 1);
    k.apply(0, 3, &[prop(2, PropId::AccessibilityRole, "group")])
        .unwrap();
    assert_eq!(height(&mut k), words_alone);
    k.apply(0, 4, &[prop(2, PropId::AccessibilityRole, "tablist")])
        .unwrap();
    assert_eq!(height(&mut k), 31.0, "asked again as new");
    assert_eq!(asked.borrow().len(), 2);
    // A decline goes the same way
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    height(&mut k);
    k.set_intrinsic_size(2, None).unwrap();
    k.apply(0, 2, &[prop(2, PropId::AccessibilityRole, "group")])
        .unwrap();
    height(&mut k);
    k.apply(0, 3, &[prop(2, PropId::AccessibilityRole, "tablist")])
        .unwrap();
    assert_eq!(height(&mut k), 31.0, "asked again as new");
    assert_eq!(asked.borrow().len(), 2);

    // A picture or a control with a group's role keeps its own size
    let (mut k, _, _) = group("tablist", &WORDS, &[]);
    k.apply(
        0,
        2,
        &[
            create(40, NodeType::Image),
            prop(40, PropId::AccessibilityRole, "tablist"),
            Op::SetChildren {
                id: 1,
                children: vec![2, 40],
            },
        ],
    )
    .unwrap();
    k.set_intrinsic_size(40, Some((24.0, 12.0))).unwrap();
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    let picture = k.node(40).unwrap().frame;
    assert_eq!(
        picture.width,
        2.0 * picture.height,
        "its reported size's ratio"
    );

    // A fixed child, which its host lifts out of the button: not asked about
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    k.apply(0, 2, &[style(20, &[(StyleId::PositionType, "fixed")])])
        .unwrap();
    height(&mut k);
    assert!(asked.borrow().is_empty());

    // A table's column header with the role is its native header's to size: not asked about
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    k.apply(
        0,
        2,
        &[
            create(60, NodeType::View),
            prop(60, PropId::SemanticTag, "thead"),
            create(61, NodeType::View),
            prop(61, PropId::SemanticTag, "tr"),
            prop(2, PropId::SemanticTag, "th"),
            Op::SetChildren {
                id: 61,
                children: vec![2],
            },
            Op::SetChildren {
                id: 60,
                children: vec![61],
            },
            Op::SetChildren {
                id: 1,
                children: vec![60],
            },
        ],
    )
    .unwrap();
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    assert!(asked.borrow().is_empty());

    // A group with a member out of flow, which its host may lift out of the group (a fixed one, a popover in the
    // top layer): not asked about
    for op in [
        style(10, &[(StyleId::PositionType, "fixed")]),
        prop(10, PropId::Popover, "auto"),
        prop(10, PropId::SharedElement, "hero"),
    ] {
        let (mut k, asked, _) = group("tablist", &WORDS, &[]);
        k.apply(0, 2, &[op]).unwrap();
        height(&mut k);
        assert!(asked.borrow().is_empty());
    }

    // Groups iOS keeps as authored or shows as a tab bar
    let (mut unpressed, asked, _) = build(NodeType::View, "tablist", &WORDS, &[], false);
    height(&mut unpressed);
    assert!(
        asked.borrow().is_empty(),
        "tabs that handle no press are not segments"
    );
    for (role, members, rows) in [
        ("tablist", &[Member::Words("Only")][..], &[][..]),
        (
            "tablist",
            &[
                Member::SymbolOverWords("Home"),
                Member::SymbolOverWords("Saved"),
            ][..],
            &[][..],
        ),
        ("tablist", &WORDS[..], &[(StyleId::Appearance, "none")][..]),
    ] {
        let (mut k, asked, _) = group(role, members, rows);
        height(&mut k);
        assert!(asked.borrow().is_empty());
    }
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    k.apply(
        0,
        2,
        &[prop(2, PropId::AccessibilityOrientation, "vertical")],
    )
    .unwrap();
    height(&mut k);
    assert!(asked.borrow().is_empty());
    // A text the kernel cannot read as its host does: not asked about
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    k.apply(0, 2, &[prop(20, PropId::Markup, "markdown")])
        .unwrap();
    height(&mut k);
    assert!(asked.borrow().is_empty());

    // The Mac's control is as wide as its segments; its words are its texts' as written, but those not shown
    metrics::set_column(Column::Mac);
    let (mut mac, asked, _) = group("tablist", &WORDS, &[]);
    mac.apply(0, 2, &[style(1, &[(StyleId::AlignItems, "flex-start")])])
        .unwrap();
    assert_eq!(width(&mut mac), 150.0, "its narrowest, the titles' width");
    let (mut spaced, asked_spaced, _) = group("tablist", &WORDS, &[]);
    spaced
        .apply(
            0,
            2,
            &[
                prop(20, PropId::Text, "Alpha  Beta"),
                create(21, NodeType::Text),
                prop(21, PropId::Text, "Hidden"),
                style(21, &[(StyleId::Display, "none")]),
                Op::SetChildren {
                    id: 10,
                    children: vec![20, 21],
                },
            ],
        )
        .unwrap();
    width(&mut spaced);
    assert_eq!(
        asked_spaced.borrow()[0].segments[0],
        SegmentFace::Title("Alpha  Beta".into())
    );
    // A title is its words as shown, transformed
    let (mut upper, asked_upper, _) = group("tablist", &WORDS, &[]);
    upper
        .apply(0, 2, &[style(20, &[(StyleId::TextTransform, "uppercase")])])
        .unwrap();
    width(&mut upper);
    assert_eq!(
        asked_upper.borrow()[0].segments[0],
        SegmentFace::Title("READING".into())
    );
    let padded = [
        (StyleId::BoxSizing, "border-box"),
        (StyleId::PaddingLeft, "5px"),
    ];
    let (mut padded, _, _) = group("tablist", &WORDS, &padded);
    padded
        .apply(0, 2, &[style(1, &[(StyleId::AlignItems, "flex-start")])])
        .unwrap();
    assert_eq!(width(&mut padded), 155.0, "with its padding on each axis");
    // A report stands through a role cleared and restored in one commit, which its host sees as no change, and until
    // the group leaves the role, which takes its size on the Mac too
    mac.set_intrinsic_size(2, Some((170.0, 31.0))).unwrap();
    assert_eq!(width(&mut mac), 170.0);
    mac.apply(
        0,
        3,
        &[
            prop(2, PropId::AccessibilityRole, "group"),
            prop(2, PropId::AccessibilityRole, "tablist"),
        ],
    )
    .unwrap();
    assert_eq!(width(&mut mac), 170.0, "the report stands");
    mac.apply(0, 4, &[prop(2, PropId::AccessibilityRole, "group")])
        .unwrap();
    assert!(width(&mut mac) < 150.0, "its tabs' own width");
    drop(asked);
    // A symbol is its SF Symbol, as its button draws it; a role with none draws a custom icon: not asked about
    let symbols = [Member::NativeSymbol, Member::NativeSymbol];
    let (mut k, asked, _) = group("tablist", &symbols, &[]);
    k.apply(0, 2, &[prop(20, PropId::ImageSource, "symbol:add")])
        .unwrap();
    height(&mut k);
    assert_eq!(
        asked.borrow()[0].segments,
        [
            SegmentFace::Symbol("plus".into()),
            SegmentFace::Symbol("star".into())
        ]
    );
    let (mut k, asked, _) = group("tablist", &symbols, &[]);
    k.apply(
        0,
        2,
        &[prop(20, PropId::ImageSource, "symbol:no-such-role")],
    )
    .unwrap();
    height(&mut k);
    assert!(asked.borrow().is_empty());
    // A title the tab's label or another element names otherwise, and a picture: not asked about
    for ops in [
        vec![prop(10, PropId::AccessibilityLabel, "Books read")],
        vec![prop(10, PropId::AccessibilityLabelledBy, "elsewhere")],
        vec![prop(20, PropId::AccessibilityLabelledBy, "elsewhere")],
    ] {
        let (mut k, asked, _) = group("tablist", &WORDS, &[]);
        k.apply(0, 2, &ops).unwrap();
        height(&mut k);
        assert!(asked.borrow().is_empty());
    }
    let (mut k, asked, _) = group("tablist", &WORDS, &[]);
    k.apply(0, 2, &[prop(10, PropId::AccessibilityLabel, "")])
        .unwrap();
    height(&mut k);
    assert_eq!(asked.borrow().len(), 1, "an empty label names nothing");
    let (mut k, asked, _) = group("tablist", &[Member::Picture, Member::Picture], &[]);
    height(&mut k);
    assert!(asked.borrow().is_empty());
    // A Mac list, whose rows a table may take: not asked about
    let (mut k, asked, _) = build(NodeType::List, "tablist", &WORDS, &[], true);
    k.compute_layout(1, Offer::definite(390., 800.)).unwrap();
    assert!(asked.borrow().is_empty());

    metrics::set_column(Column::Web);
    let (mut web, asked, _) = group("tablist", &WORDS, &[]);
    let (mut web_words, _, _) = group("tablist", &WORDS, &[(StyleId::Appearance, "none")]);
    assert_eq!(
        height(&mut web),
        height(&mut web_words),
        "the web draws the authored tabs"
    );
    assert!(asked.borrow().is_empty());
}
