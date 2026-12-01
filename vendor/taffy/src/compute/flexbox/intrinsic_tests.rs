use crate::geometry::{Line, Size};
use crate::prelude::*;
use crate::tree::{LayoutPartialTreeExt, SizingMode};
use crate::Overflow;

// Chrome 151.0.7922.34, 2026-10-18: width:max-content wrappers around
// wrapping rows, including an item whose automatic minimum is disabled.
#[test]
fn wrapping_max_content_is_floored_by_min_content() {
    let mut failures = Vec::new();
    for (name, preferred, content, margin, minimum, maximum, wrap, expected) in [
        ("preferred", length(100.0), None, 0.0, auto(), auto(), FlexWrap::Wrap, 100.0),
        ("contents", auto(), Some(100.0), 0.0, length(0.0), auto(), FlexWrap::Wrap, 100.0),
        ("margin", length(100.0), None, -10.0, auto(), auto(), FlexWrap::Wrap, 90.0),
        ("maximum", length(100.0), None, 0.0, auto(), length(80.0), FlexWrap::Wrap, 80.0),
        ("nowrap", length(100.0), None, 0.0, auto(), auto(), FlexWrap::NoWrap, 40.0),
    ] {
        let mut tree = TaffyTree::<()>::new();
        let children: Vec<_> = content.into_iter().map(|width| tree.new_leaf(Style {
            display: Display::Block,
            size: Size { width: length(width), height: length(10.0) },
            ..Default::default()
        }).unwrap()).collect();
        let item = tree.new_with_children(Style {
            display: Display::Block,
            size: Size { width: preferred, height: length(20.0) },
            flex_basis: length(40.0),
            min_size: Size { width: minimum, height: auto() },
            margin: crate::geometry::Rect { right: length(margin), ..zero() },
            ..Default::default()
        }, &children).unwrap();
        let row = tree.new_with_children(Style {
            flex_wrap: wrap,
            max_size: Size { width: maximum, height: auto() },
            ..Default::default()
        }, &[item]).unwrap();
        for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
            tree.mark_dirty(row).unwrap();
            let size = tree.as_layout_tree().measure_child_size_both(
                row, Size::NONE, Size::NONE, Size::MAX_CONTENT, mode, Line::FALSE,
            );
            if size != (Size { width: expected, height: 20.0 }) {
                failures.push(format!("{name}; {mode:?}: {size:?}, Chrome {expected}×20"));
            }
        }
        tree.mark_dirty(row).unwrap();
        tree.compute_layout(row, Size::MAX_CONTENT).unwrap();
        let size = tree.layout(row).unwrap().size;
        if size != (Size { width: expected, height: 20.0 }) {
            failures.push(format!("{name}; layout: {size:?}, Chrome {expected}×20"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: intrinsic row widths use the
// hypothetical main size only when a definite basis cannot flex to the contribution.
#[test]
fn intrinsic_row_contributions_respect_definite_flex_bases() {
    let mut failures = Vec::new();
    for (name, width, basis, grow, shrink, minimum, maximum, content, expected) in [
        ("non-growing", length(100.0), length(40.0), 0.0, 1.0, auto(), auto(), None, 40.0),
        ("non-shrinking", length(100.0), length(40.0), 0.0, 0.0, auto(), auto(), None, 40.0),
        ("grow", length(100.0), length(40.0), 1.0, 1.0, auto(), auto(), None, 100.0),
        ("larger basis", length(30.0), length(140.0), 0.0, 1.0, auto(), auto(), None, 30.0),
        ("automatic minimum", auto(), length(40.0), 0.0, 1.0, auto(), auto(), Some(100.0), 100.0),
        ("minimum", length(100.0), length(40.0), 0.0, 1.0, length(70.0), auto(), None, 70.0),
        ("maximum", length(100.0), length(40.0), 0.0, 1.0, auto(), length(30.0), None, 30.0),
        ("non-shrinking maximum", length(30.0), length(140.0), 0.0, 0.0, auto(), length(70.0), None, 70.0),
        ("percentage", length(100.0), percent(0.5), 0.0, 1.0, auto(), auto(), None, 100.0),
        ("auto", length(100.0), auto(), 0.0, 1.0, auto(), auto(), None, 100.0),
        ("content", length(100.0), Dimension::content(), 0.0, 1.0, auto(), auto(), Some(10.0), 100.0),
        ("content non-shrinking", length(30.0), Dimension::content(), 0.0, 0.0, auto(), auto(), Some(100.0), 30.0),
    ] {
        let mut tree = TaffyTree::<()>::new();
        let children: Vec<_> = content.into_iter().map(|width| tree.new_leaf(Style {
            display: Display::Block,
            size: Size { width: length(width), height: length(10.0) },
            ..Default::default()
        }).unwrap()).collect();
        let item = tree.new_with_children(Style {
            display: Display::Block,
            size: Size { width, height: length(20.0) },
            min_size: Size { width: minimum, height: auto() },
            max_size: Size { width: maximum, height: auto() },
            flex_basis: basis,
            flex_grow: grow,
            flex_shrink: shrink,
            ..Default::default()
        }, &children).unwrap();
        let row = tree.new_with_children(Style::default(), &[item]).unwrap();
        for width in [AvailableSpace::MinContent, AvailableSpace::MaxContent] {
            for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                tree.mark_dirty(row).unwrap();
                let size = tree.as_layout_tree().measure_child_size_both(
                    row, Size::NONE, Size::NONE, Size { width, height: AvailableSpace::MaxContent },
                    mode, Line::FALSE,
                );
                if size != (Size { width: expected, height: 20.0 }) {
                    failures.push(format!("{name}; {width:?}; {mode:?}: {size:?}, Chrome {expected}×20"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: min-content and max-content rows.
// A ratio can resolve a content basis without making its used basis definite.
#[test]
fn ratio_content_bases_do_not_clamp_intrinsic_contributions() {
    let mut failures = Vec::new();
    for (name, width, basis, minimum, shrink, expected) in [
        ("content", 100.0, Dimension::content(), length(0.0), 1.0, 100.0),
        ("content cannot shrink", 10.0, Dimension::content(), length(0.0), 0.0, 10.0),
        ("content automatic minimum", 100.0, Dimension::content(), auto(), 1.0, 100.0),
        ("min-content", 100.0, Dimension::min_content(), length(0.0), 1.0, 100.0),
        ("max-content", 100.0, Dimension::max_content(), length(0.0), 1.0, 100.0),
        ("auto preferred", 100.0, auto(), length(0.0), 1.0, 100.0),
        ("length", 100.0, length(40.0), length(0.0), 1.0, 40.0),
    ] {
        let mut tree = TaffyTree::<()>::new();
        let item = tree.new_leaf(Style {
            display: Display::Block,
            size: Size { width: length(width), height: length(20.0) },
            aspect_ratio: Some(1.0),
            min_size: Size { width: minimum, height: auto() },
            flex_basis: basis,
            flex_shrink: shrink,
            ..Default::default()
        }).unwrap();
        let row = tree.new_with_children(Style::default(), &[item]).unwrap();
        for width in [AvailableSpace::MinContent, AvailableSpace::MaxContent] {
            for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                tree.mark_dirty(row).unwrap();
                let size = tree.as_layout_tree().measure_child_size_both(
                    row, Size::NONE, Size::NONE, Size { width, height: AvailableSpace::MaxContent },
                    mode, Line::FALSE,
                );
                if size != (Size { width: expected, height: 20.0 }) {
                    failures.push(format!("{name}; {width:?}; {mode:?}: {size:?}, Chrome {expected}×20"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: max-content rows and columns.
#[test]
fn zero_inner_flex_bases_preserve_negative_contributions() {
    let mut failures = Vec::new();
    for direction in [FlexDirection::Row, FlexDirection::Column] {
        let size = |main| if direction.is_row() {
            Size { width: length(main), height: length(20.0) }
        } else {
            Size { width: length(20.0), height: length(main) }
        };
        for (grow, margin, expected) in [(0.0, -10.0, 20.0), (1.0, -10.0, 20.0), (0.0, 10.0, 40.0)] {
            let mut tree = TaffyTree::<()>::new();
            let item = tree.new_leaf(Style {
                size: size(0.0),
                flex_basis: length(0.0),
                flex_grow: grow,
                margin: if direction.is_row() {
                    crate::geometry::Rect { right: length(margin), ..zero() }
                } else {
                    crate::geometry::Rect { bottom: length(margin), ..zero() }
                },
                ..Default::default()
            }).unwrap();
            let sibling = tree.new_leaf(Style { size: size(30.0), ..Default::default() }).unwrap();
            let root = tree.new_with_children(Style { flex_direction: direction, ..Default::default() }, &[item, sibling]).unwrap();
            for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                tree.mark_dirty(root).unwrap();
                let measured = tree.as_layout_tree().measure_child_size_both(
                    root, Size::NONE, Size::NONE, Size::MAX_CONTENT, mode, Line::FALSE,
                ).main(direction);
                if measured != expected {
                    failures.push(format!("{direction:?}; grow {grow}; margin {margin}; {mode:?}: {measured}, Chrome {expected}"));
                }
            }
            tree.mark_dirty(root).unwrap();
            tree.compute_layout(root, Size::MAX_CONTENT).unwrap();
            let measured = tree.layout(root).unwrap().size.main(direction);
            if measured != expected {
                failures.push(format!("{direction:?}; grow {grow}; margin {margin}; layout: {measured}, Chrome {expected}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: stretch supplies the percentage basis
// when it changes the ratio item's height; content growth alone does not.
#[test]
fn stretched_ratio_percentage_height_uses_the_final_cross_size() {
    let mut failures = Vec::new();
    for (name, height, minimum, maximum, align, content, item_height, percentage_height) in [
        ("capped", auto(), auto(), length(30.0), AlignSelf::STRETCH, false, 30.0, 30.0),
        ("definite", length(30.0), auto(), auto(), AlignSelf::STRETCH, false, 30.0, 30.0),
        ("start", auto(), auto(), length(30.0), AlignSelf::FLEX_START, false, 50.0, 50.0),
        ("content growth", auto(), auto(), auto(), AlignSelf::STRETCH, true, 130.0, 50.0),
        ("capped content", auto(), auto(), length(100.0), AlignSelf::STRETCH, true, 100.0, 100.0),
        ("unchanged cap", auto(), auto(), length(130.0), AlignSelf::STRETCH, true, 130.0, 50.0),
        ("definite content", length(130.0), auto(), auto(), AlignSelf::STRETCH, true, 130.0, 130.0),
        ("minimum", auto(), length(80.0), auto(), AlignSelf::STRETCH, false, 80.0, 80.0),
    ] {
        let mut tree = TaffyTree::<()>::new();
        let percentage = tree.new_leaf(Style {
            display: Display::Block,
            size: Size { width: length(20.0), height: percent(1.0) },
            ..Default::default()
        }).unwrap();
        let mut children = vec![percentage];
        if content {
            children.push(tree.new_leaf(Style {
                display: Display::Block,
                size: Size { width: length(20.0), height: length(80.0) },
                ..Default::default()
            }).unwrap());
        }
        let item = tree.new_with_children(Style {
            display: Display::Block,
            size: Size { width: length(100.0), height: auto() },
            aspect_ratio: Some(2.0),
            align_self: Some(align),
            ..Default::default()
        }, &children).unwrap();
        let row = tree.new_with_children(Style {
            size: Size { width: length(100.0), height },
            min_size: Size { width: auto(), height: minimum },
            max_size: Size { width: auto(), height: maximum },
            ..Default::default()
        }, &[item]).unwrap();
        let root = tree.new_with_children(Style {
            display: Display::Block,
            size: Size { width: length(800.0), height: length(600.0) },
            ..Default::default()
        }, &[row]).unwrap();
        tree.compute_layout(root, Size {
            width: AvailableSpace::Definite(800.0), height: AvailableSpace::Definite(600.0),
        }).unwrap();
        for (node, width, height, y) in [
            (item, 100.0, item_height, 0.0),
            (percentage, 20.0, percentage_height, 0.0),
        ].into_iter().chain(content.then(|| (children[1], 20.0, 80.0, percentage_height))) {
            let layout = tree.layout(node).unwrap();
            let frame = [layout.location.x, layout.location.y, layout.size.width, layout.size.height];
            let expected = [0.0, y, width, height];
            if frame != expected {
                failures.push(format!("{name}; {node:?}: {frame:?}, Chrome {expected:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn fractional_cross_margins_do_not_make_content_growth_a_stretch() {
    let mut failures = Vec::new();
    for (name, top, bottom, row_min, row_max, item_max, item_height, percentage_height) in [
        ("top", 200.0, 0.0, auto(), auto(), auto(), 110.1, 50.0),
        ("bottom", 0.0, 200.0, auto(), auto(), auto(), 110.1, 50.0),
        ("split", 100.25, 99.75, auto(), auto(), auto(), 110.1, 50.0),
        ("fractional", 200.125, 20.25, auto(), auto(), auto(), 110.1, 50.0),
        ("negative", -100.0, 0.0, auto(), auto(), auto(), 110.1, 50.0),
        ("negative stretch", -200.0, 0.0, auto(), auto(), auto(), 200.0, 200.0),
        ("maximum cancels stretch", 200.0, 0.0, length(400.0), auto(), length(110.1), 110.1, 50.0),
        ("unchanged cap", 200.0, 0.0, auto(), length(310.1), auto(), 110.1, 50.0),
        ("smaller cap", 200.0, 0.0, auto(), length(300.0), auto(), 100.0, 100.0),
        ("larger minimum", 200.0, 0.0, length(320.0), auto(), auto(), 120.0, 120.0),
    ] {
        let mut tree = TaffyTree::<()>::new();
        tree.disable_rounding();
        let percentage = tree.new_leaf(Style {
            display: Display::Block,
            size: Size { width: length(20.0), height: percent(1.0) },
            ..Default::default()
        }).unwrap();
        let following = tree.new_leaf(Style {
            display: Display::Block,
            size: Size { width: length(20.0), height: length(60.1) },
            ..Default::default()
        }).unwrap();
        let item = tree.new_with_children(Style {
            display: Display::Block,
            size: Size { width: length(100.0), height: auto() },
            max_size: Size { width: auto(), height: item_max },
            margin: crate::geometry::Rect { top: length(top), bottom: length(bottom), ..zero() },
            aspect_ratio: Some(2.0),
            ..Default::default()
        }, &[percentage, following]).unwrap();
        let row = tree.new_with_children(Style {
            size: Size { width: length(100.0), height: auto() },
            min_size: Size { width: auto(), height: row_min },
            max_size: Size { width: auto(), height: row_max },
            ..Default::default()
        }, &[item]).unwrap();
        tree.compute_layout(row, Size {
            width: AvailableSpace::Definite(800.0), height: AvailableSpace::Definite(600.0),
        }).unwrap();
        for (node, y, width, height) in [
            (item, top, 100.0, item_height),
            (percentage, 0.0, 20.0, percentage_height),
            (following, percentage_height, 20.0, 60.1),
        ] {
            let layout = tree.layout(node).unwrap();
            let frame = [layout.location.x, layout.location.y, layout.size.width, layout.size.height];
            let expected = [0.0, y, width, height];
            if frame.iter().zip(expected).any(|(actual, expected)| (actual - expected).abs() > 0.01) {
                failures.push(format!("{name}; {node:?}: {frame:?}, expected {expected:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: a 100px-wide ratio item containing
// a percentage child followed by a 60.1px child. Container insets must
// not turn its natural height into a definite percentage basis.
#[test]
fn container_insets_do_not_make_content_growth_a_stretch() {
    let mut failures = Vec::new();
    for position in [Position::Relative, Position::Absolute] {
        for (name, padding, border, minimum, maximum, item_max, following_height, percentage_height) in [
            ("unit boundary", 200.3, 0.0, auto(), length(400.0), auto(), 60.125, 50.0),
            ("padding", 200.0, 0.0, auto(), length(400.0), auto(), 60.1, 50.0),
            ("border", 0.0, 100.0, auto(), length(400.0), auto(), 60.1, 50.0),
            ("padding and border", 100.0, 100.0, auto(), length(400.0), auto(), 60.1, 50.0),
            ("subunit cap", 200.0, 0.0, auto(), length(110.095), auto(), 60.1, 50.0),
            ("fractional cap", 200.0, 0.0, auto(), length(110.09), auto(), 60.1, 110.078125),
            ("same unit minimum 110.102", 200.0, 0.0, length(110.102), length(400.0), auto(), 60.1, 50.0),
            ("same unit minimum 110.108", 200.0, 0.0, length(110.108), length(400.0), auto(), 60.1, 50.0),
            ("same unit minimum 110.109", 200.0, 0.0, length(110.109), length(400.0), auto(), 60.1, 50.0),
            ("unit shrink", 200.0, 0.0, auto(), length(110.078125), auto(), 60.1, 110.078125),
            ("unit grow", 200.0, 0.0, length(110.109375), length(400.0), auto(), 60.1, 110.109375),
            ("maximum cancels stretch", 200.0, 0.0, length(120.0), length(400.0), length(110.1), 60.1, 50.0),
        ] {
            let mut tree = TaffyTree::<()>::new();
            tree.disable_rounding();
            let percentage = tree.new_leaf(Style {
                display: Display::Block,
                size: Size { width: length(20.0), height: percent(1.0) },
                ..Default::default()
            }).unwrap();
            let following = tree.new_leaf(Style {
                display: Display::Block,
                size: Size { width: length(20.0), height: length(following_height) },
                ..Default::default()
            }).unwrap();
            let item = tree.new_with_children(Style {
                display: Display::Block,
                size: Size { width: length(100.0), height: auto() },
                max_size: Size { width: auto(), height: item_max },
                aspect_ratio: Some(2.0),
                ..Default::default()
            }, &[percentage, following]).unwrap();
            let row = tree.new_with_children(Style {
                position,
                box_sizing: BoxSizing::ContentBox,
                size: Size { width: length(100.0), height: auto() },
                min_size: Size { width: auto(), height: minimum },
                max_size: Size { width: auto(), height: maximum },
                padding: crate::geometry::Rect { top: length(padding), ..zero() },
                border: crate::geometry::Rect { top: length(border), bottom: length(border), ..zero() },
                ..Default::default()
            }, &[item]).unwrap();
            let root = tree.new_with_children(Style {
                display: Display::Block,
                position: Position::Relative,
                size: Size { width: length(800.0), height: length(600.0) },
                ..Default::default()
            }, &[row]).unwrap();
            tree.compute_layout(root, Size::MAX_CONTENT).unwrap();
            let height = tree.layout(percentage).unwrap().size.height;
            let following_y = tree.layout(following).unwrap().location.y;
            if [height, following_y].into_iter().any(|value| {
                crate::util::sys::floor(value * 64.0) != percentage_height * 64.0
            }) {
                failures.push(format!(
                    "{position:?} {name}: percentage {height}, following y {following_y}; Chrome {percentage_height}",
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: rows inside width:min-content wrappers.
#[test]
fn wrapping_min_content_width_uses_contents_independently_of_flex_basis() {
    let mut failures = Vec::new();
    for (name, content, preferred, shrink, minimum, overflow, wrap, width, item_width, reverse_x) in [
        ("zero minimum", 100.0, auto(), 0.0, length(0.0), Overflow::Visible, FlexWrap::Wrap, 100.0, 60.0, 40.0),
        ("hidden overflow", 100.0, auto(), 0.0, auto(), Overflow::Hidden, FlexWrap::Wrap, 100.0, 60.0, 40.0),
        ("shrinkable", 100.0, auto(), 1.0, length(0.0), Overflow::Visible, FlexWrap::Wrap, 100.0, 60.0, 40.0),
        ("automatic minimum", 100.0, auto(), 0.0, auto(), Overflow::Visible, FlexWrap::Wrap, 100.0, 100.0, 0.0),
        ("preferred width", 100.0, length(60.0), 0.0, length(0.0), Overflow::Visible, FlexWrap::Wrap, 60.0, 60.0, 0.0),
        ("narrow contents rigid", 20.0, auto(), 0.0, length(0.0), Overflow::Visible, FlexWrap::Wrap, 20.0, 60.0, -40.0),
        ("narrow contents shrinkable", 20.0, auto(), 1.0, length(0.0), Overflow::Visible, FlexWrap::Wrap, 20.0, 20.0, 0.0),
        ("preferred width narrow contents", 20.0, length(60.0), 0.0, length(0.0), Overflow::Visible, FlexWrap::Wrap, 60.0, 60.0, 0.0),
        ("nowrap", 100.0, auto(), 0.0, length(0.0), Overflow::Visible, FlexWrap::NoWrap, 180.0, 60.0, 120.0),
    ] {
        for direction in [FlexDirection::Row, FlexDirection::RowReverse] {
            let mut tree = TaffyTree::<()>::new();
            let items: Vec<_> = (0..3).map(|_| {
                let child = tree.new_leaf(Style {
                    size: Size { width: length(content), height: length(10.0) },
                    ..Default::default()
                }).unwrap();
                tree.new_with_children(Style {
                    display: Display::Block,
                    size: Size { width: preferred, height: length(100.0) },
                    min_size: Size { width: minimum, height: auto() },
                    flex_basis: if preferred.is_auto() { length(60.0) } else { auto() },
                    flex_shrink: shrink,
                    overflow: crate::geometry::Point { x: overflow, y: overflow },
                    ..Default::default()
                }, &[child]).unwrap()
            }).collect();
            let row = tree.new_with_children(Style {
                flex_direction: direction,
                flex_wrap: wrap,
                align_content: AlignContent::FLEX_START,
                ..Default::default()
            }, &items).unwrap();
            let available = Size { width: AvailableSpace::MinContent, height: AvailableSpace::MaxContent };
            let expected = Size { width, height: if wrap == FlexWrap::NoWrap { 100.0 } else { 300.0 } };
            for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                tree.mark_dirty(row).unwrap();
                let size = tree.as_layout_tree().measure_child_size_both(
                    row, Size::NONE, Size::NONE, available, mode, Line::FALSE,
                );
                if size != expected {
                    failures.push(format!("{name}; {direction:?}; {mode:?}: {size:?}, Chrome {expected:?}"));
                }
            }
            tree.mark_dirty(row).unwrap();
            tree.compute_layout(row, available).unwrap();
            let size = tree.layout(row).unwrap().size;
            if size != expected {
                failures.push(format!("{name}; {direction:?}; layout: {size:?}, Chrome {expected:?}"));
            }
            for (index, item) in items.into_iter().enumerate() {
                let layout = tree.layout(item).unwrap();
                let x = if direction == FlexDirection::RowReverse { reverse_x } else { 0.0 };
                let (x, y) = if wrap == FlexWrap::NoWrap {
                    (x + index as f32 * if direction == FlexDirection::RowReverse { -60.0 } else { 60.0 }, 0.0)
                } else {
                    (x, index as f32 * 100.0)
                };
                let got = [layout.location.x, layout.location.y, layout.size.width, layout.size.height];
                let want = [x, y, item_width, 100.0];
                if got != want {
                    failures.push(format!("{name}; {direction:?}; item {index}: {got:?}, Chrome {want:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: width:min-content wrappers. The
// intrinsic width can fit several bases, or be smaller than a maximum
// that initially put several items on one line.
#[test]
fn min_content_rows_wrap_at_their_resolved_width() {
    let mut failures = Vec::new();
    for (content, basis, maximum, width, height, xs, reverse_xs, ys) in [
        (200.0, 60.0, auto(), 200.0, 100.0, [0.0, 60.0, 120.0], [140.0, 80.0, 20.0], [0.0; 3]),
        (100.0, 0.0, auto(), 100.0, 100.0, [0.0; 3], [100.0; 3], [0.0; 3]),
        (100.0, 60.0, length(400.0), 100.0, 300.0, [0.0; 3], [40.0; 3], [0.0, 100.0, 200.0]),
        (100.0, 60.0, length(90.0), 90.0, 300.0, [0.0; 3], [30.0; 3], [0.0, 100.0, 200.0]),
    ] {
        for direction in [FlexDirection::Row, FlexDirection::RowReverse] {
            let mut tree = TaffyTree::<()>::new();
            let items: Vec<_> = (0..3).map(|_| {
                let child = tree.new_leaf(Style {
                    size: Size { width: length(content), height: length(10.0) },
                    ..Default::default()
                }).unwrap();
                tree.new_with_children(Style {
                    display: Display::Block,
                    size: Size { width: auto(), height: length(100.0) },
                    min_size: Size { width: length(0.0), height: auto() },
                    flex_basis: length(basis),
                    flex_shrink: 0.0,
                    ..Default::default()
                }, &[child]).unwrap()
            }).collect();
            let row = tree.new_with_children(Style {
                flex_direction: direction,
                flex_wrap: FlexWrap::Wrap,
                max_size: Size { width: maximum, height: auto() },
                align_content: AlignContent::FLEX_START,
                ..Default::default()
            }, &items).unwrap();
            let available = Size { width: AvailableSpace::MinContent, height: AvailableSpace::MaxContent };
            let expected = Size { width, height };
            for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                tree.mark_dirty(row).unwrap();
                let size = tree.as_layout_tree().measure_child_size_both(
                    row, Size::NONE, Size::NONE, available, mode, Line::FALSE,
                );
                if size != expected {
                    failures.push(format!("content {content}; basis {basis}; {direction:?}; {mode:?}: {size:?}, Chrome {expected:?}"));
                }
            }
            tree.mark_dirty(row).unwrap();
            tree.compute_layout(row, available).unwrap();
            let size = tree.layout(row).unwrap().size;
            if size != expected {
                failures.push(format!("content {content}; basis {basis}; {direction:?}; layout: {size:?}, Chrome {expected:?}"));
            }
            let xs = if direction == FlexDirection::RowReverse { reverse_xs } else { xs };
            for (index, item) in items.into_iter().enumerate() {
                let layout = tree.layout(item).unwrap();
                let got = [layout.location.x, layout.location.y, layout.size.width, layout.size.height];
                let want = [xs[index], ys[index], basis, 100.0];
                if got != want {
                    failures.push(format!("content {content}; basis {basis}; {direction:?}; item {index}: {got:?}, Chrome {want:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: width:min-content wrappers around a
// 100px item followed by two items whose nested rows contain 40px boxes.
#[test]
fn min_content_rows_remeasure_content_dependent_bases() {
    let mut failures = Vec::new();
    for (name, block, basis, preferred, maximum, item_width, height) in [
        ("nested auto", false, auto(), auto(), auto(), 80.0, 300.0),
        ("block auto", true, auto(), auto(), auto(), 80.0, 300.0),
        ("definite basis", false, length(40.0), auto(), auto(), 40.0, 200.0),
        ("capped auto", false, auto(), auto(), length(60.0), 60.0, 300.0),
        ("percentage width", false, auto(), percent(0.5), auto(), 50.0, 200.0),
    ] {
        for direction in [FlexDirection::Row, FlexDirection::RowReverse] {
            let mut tree = TaffyTree::<()>::new();
            let first = tree.new_leaf(Style {
                size: Size { width: length(100.0), height: length(100.0) },
                ..Default::default()
            }).unwrap();
            let mut items = vec![first];
            for _ in 0..2 {
                let mut children: Vec<_> = (0..2).map(|_| tree.new_leaf(Style {
                    size: Size { width: length(40.0), height: length(10.0) },
                    ..Default::default()
                }).unwrap()).collect();
                if block {
                    children = vec![tree.new_with_children(Style {
                        flex_wrap: FlexWrap::Wrap,
                        align_content: AlignContent::FLEX_START,
                        ..Default::default()
                    }, &children).unwrap()];
                }
                items.push(tree.new_with_children(Style {
                    display: if block { Display::Block } else { Display::Flex },
                    size: Size { width: preferred, height: length(100.0) },
                    min_size: Size { width: length(0.0), height: auto() },
                    max_size: Size { width: maximum, height: auto() },
                    flex_basis: basis,
                    flex_wrap: FlexWrap::Wrap,
                    align_content: AlignContent::FLEX_START,
                    ..Default::default()
                }, &children).unwrap());
            }
            let row = tree.new_with_children(Style {
                flex_direction: direction,
                flex_wrap: FlexWrap::Wrap,
                align_content: AlignContent::FLEX_START,
                ..Default::default()
            }, &items).unwrap();
            let available = Size { width: AvailableSpace::MinContent, height: AvailableSpace::MaxContent };
            let expected = Size { width: 100.0, height };
            for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                tree.mark_dirty(row).unwrap();
                let size = tree.as_layout_tree().measure_child_size_both(
                    row, Size::NONE, Size::NONE, available, mode, Line::FALSE,
                );
                if size != expected {
                    failures.push(format!("{name}; {direction:?}; {mode:?}: {size:?}, Chrome {expected:?}"));
                }
            }
            tree.mark_dirty(row).unwrap();
            tree.compute_layout(row, available).unwrap();
            let size = tree.layout(row).unwrap().size;
            if size != expected {
                failures.push(format!("{name}; {direction:?}; layout: {size:?}, Chrome {expected:?}"));
            }
            for (index, item) in items.into_iter().enumerate() {
                let layout = tree.layout(item).unwrap();
                let (x, y, width) = match index {
                    0 => (0.0, 0.0, 100.0),
                    _ if height == 300.0 => (0.0, index as f32 * 100.0, item_width),
                    _ => ((index - 1) as f32 * item_width, 100.0, item_width),
                };
                let x = if direction == FlexDirection::RowReverse { 100.0 - x - width } else { x };
                let got = [layout.location.x, layout.location.y, layout.size.width, layout.size.height];
                let want = [x, y, width, 100.0];
                if got != want {
                    failures.push(format!("{name}; {direction:?}; item {index}: {got:?}, Chrome {want:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: rows inside width:max-content wrappers.
#[test]
fn capped_max_content_rows_measure_their_wrapped_height() {
    let mut failures = Vec::new();
    for (width, gap, maximum, expected) in [
        (60.0, 0.0, 100.0, Size { width: 100.0, height: 90.0 }),
        (100.0, 0.0, 100.0, Size { width: 100.0, height: 90.0 }),
        (60.1, 0.1, 300.0, Size { width: 180.5, height: 30.0 }),
        (60.1, 0.1, 150.0, Size { width: 150.0, height: 60.0 }),
        (73.33, 0.1, 300.0, Size { width: 220.19, height: 30.0 }),
        (73.33, 0.1, 150.0, Size { width: 150.0, height: 60.0 }),
        (60.2, 0.2, 120.6, Size { width: 120.6, height: 60.0 }),
        (60.4, 0.1, 181.4, Size { width: 181.4, height: 30.0 }),
        (60.4, 0.125, 181.4, Size { width: 181.4, height: 60.0 }),
    ] {
        for direction in [FlexDirection::Row, FlexDirection::RowReverse] {
            for wrap in [FlexWrap::Wrap, FlexWrap::WrapReverse] {
                let mut tree = TaffyTree::<()>::new();
                let items: Vec<_> = (0..3).map(|_| tree.new_leaf(Style {
                    size: Size { width: length(width), height: length(30.0) },
                    flex_shrink: 0.0,
                    ..Default::default()
                }).unwrap()).collect();
                let row = tree.new_with_children(Style {
                    flex_direction: direction,
                    flex_wrap: wrap,
                    align_content: AlignContent::FLEX_START,
                    max_size: Size { width: length(maximum), height: auto() },
                    gap: Size { width: length(gap), height: length(0.0) },
                    ..Default::default()
                }, &items).unwrap();
                for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
                    tree.mark_dirty(row).unwrap();
                    let size = tree.as_layout_tree().measure_child_size_both(
                        row, Size::NONE, Size::NONE, Size::MAX_CONTENT, mode, Line::FALSE,
                    );
                    if (size.width - expected.width).abs() > 0.001 || size.height != expected.height {
                        failures.push(format!("{width}; gap {gap}; max {maximum}; {direction:?}; {wrap:?}; {mode:?}: {size:?}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Chrome 151.0.7922.34, 2026-10-18: a max-content grid item with a
// bounded width sizes its percentage-width square before its height.
#[test]
fn bounded_column_width_sizes_content_and_max_content_grid_height() {
    let mut failures = Vec::new();
    for (direction, maximum) in [
        (FlexDirection::Column, 200.0),
        (FlexDirection::Column, 100.0),
        (FlexDirection::ColumnReverse, 200.0),
    ] {
        let mut tree = TaffyTree::<()>::new();
        let square = tree.new_leaf(Style {
            size: Size { width: percent(1.0), height: auto() },
            aspect_ratio: Some(1.0),
            ..Default::default()
        }).unwrap();
        let column = tree.new_with_children(Style {
            display: Display::Flex,
            flex_direction: direction,
            size: Size { width: Dimension::max_content(), height: Dimension::max_content() },
            min_size: Size { width: length(200.0), height: auto() },
            max_size: Size { width: length(maximum), height: auto() },
            justify_self: Some(AlignSelf::START),
            align_self: Some(AlignSelf::START),
            ..Default::default()
        }, &[square]).unwrap();
        for mode in [SizingMode::ContentSize, SizingMode::InherentSize] {
            tree.mark_dirty(column).unwrap();
            let measured = tree.as_layout_tree().measure_child_size_both(
                column,
                Size::NONE,
                Size { width: Some(800.0), height: Some(600.0) },
                Size::MAX_CONTENT,
                mode,
                Line::FALSE,
            );
            if measured != (Size { width: 200.0, height: 200.0 }) {
                failures.push(format!("{direction:?}; max-width:{maximum}; {mode:?}: {measured:?}"));
            }
        }
        tree.mark_dirty(column).unwrap();
        let grid = tree.new_with_children(Style {
            display: Display::Grid,
            size: Size { width: length(800.0), height: auto() },
            rare: crate::style::RareStyle {
                grid_template_columns: vec![length(800.0)],
                grid_template_rows: vec![max_content()],
                ..crate::style::RareStyle::DEFAULT
            }.into(),
            ..Default::default()
        }, &[column]).unwrap();
        tree.compute_layout(grid, Size {
            width: AvailableSpace::Definite(800.0), height: AvailableSpace::Definite(600.0),
        }).unwrap();
        let frames: Vec<_> = [grid, column, square].into_iter().map(|node| {
            let layout = tree.layout(node).unwrap();
            [layout.location.x, layout.location.y, layout.size.width, layout.size.height]
        }).collect();
        let chrome = [[0.0, 0.0, 800.0, 200.0], [0.0, 0.0, 200.0, 200.0], [0.0, 0.0, 200.0, 200.0]];
        if frames != chrome {
            failures.push(format!("{direction:?}; max-width:{maximum}; grid: {frames:?}, Chrome {chrome:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// EXACT PATCH 84: a single-line column's intrinsic width, taken from its items' contributions, is the width the
// flex algorithm lays it out at under the same constraint: the largest outer contribution, the container's
// padding and border, and neither an absolutely positioned nor a hidden child.
#[test]
fn a_column_s_intrinsic_width_is_its_largest_item_contribution() {
    let mut tree = TaffyTree::<()>::new();
    let leaf = |tree: &mut TaffyTree<()>, style: Style| tree.new_leaf(style).unwrap();
    let narrow = leaf(&mut tree, Style {
        size: Size { width: length(30.0), height: length(10.0) },
        margin: crate::geometry::Rect { right: length(40.0), ..zero() },
        ..Default::default()
    });
    let bounded = leaf(&mut tree, Style {
        size: Size { width: length(50.0), height: length(10.0) },
        min_size: Size { width: length(60.0), height: auto() },
        ..Default::default()
    });
    let absolute = leaf(&mut tree, Style {
        position: Position::Absolute,
        size: Size { width: length(500.0), height: length(10.0) },
        ..Default::default()
    });
    let hidden = leaf(&mut tree, Style {
        display: Display::None,
        size: Size { width: length(400.0), height: length(10.0) },
        ..Default::default()
    });
    let column = tree.new_with_children(Style {
        flex_direction: FlexDirection::Column,
        padding: crate::geometry::Rect { left: length(2.0), right: length(2.0), ..zero() },
        border: crate::geometry::Rect { left: length(1.0), right: length(1.0), ..zero() },
        ..Default::default()
    }, &[narrow, bounded, absolute, hidden]).unwrap();
    for space in [Size::MIN_CONTENT, Size::MAX_CONTENT] {
        tree.mark_dirty(column).unwrap();
        let probed = tree.as_layout_tree().measure_child_size(
            column, Size::NONE, Size::NONE, space, SizingMode::ContentSize, crate::AbsoluteAxis::Horizontal, Line::FALSE,
        );
        tree.mark_dirty(column).unwrap();
        tree.compute_layout(column, space).unwrap();
        assert_eq!((probed, tree.layout(column).unwrap().size.width), (76.0, 76.0), "{space:?}");
    }
}


// EXACT PATCH 84: a column whose items' widths could read the heights the flex algorithm gives them keeps that
// algorithm. Each tree is a column at `width: min-content` in a 500px block; `chrome` is Chrome 159's width where
// it differs from the flex algorithm's.
#[test]
fn a_column_whose_items_could_read_their_heights_keeps_the_flex_algorithm() {
    use crate::tree::{LayoutInput, LayoutOutput};
    // A leaf with a context is `aaaa bbbb` at 10px a character: 40 wide on two lines, or 90 on one. Given a height
    // of 100 or more, it is half that height wide, as a measure function may read the height.
    fn measure(input: LayoutInput, _: NodeId, text: Option<&mut ()>, style: &Style) -> LayoutOutput {
        let text = text.is_some();
        crate::compute::compute_leaf_layout(input, style, |_, _| 0.0, |known, available| {
            if !text {
                return Size::ZERO;
            }
            let tall = known.height.filter(|height| *height >= 100.0).map(|height| height / 2.0);
            let width = known.width.or(tall).unwrap_or(match available.width {
                AvailableSpace::MaxContent => 90.0,
                AvailableSpace::Definite(width) if width >= 90.0 => 90.0,
                _ => 40.0,
            });
            Size { width, height: known.height.unwrap_or(if width >= 90.0 { 10.0 } else { 20.0 }) }
        })
    }
    fn block(tree: &mut TaffyTree<()>, style: Style, children: &[NodeId]) -> NodeId {
        tree.new_with_children(Style { display: Display::Block, ..style }, children).unwrap()
    }
    fn square(tree: &mut TaffyTree<()>, height: Dimension) -> NodeId {
        let style = Style { size: Size { width: auto(), height }, aspect_ratio: Some(1.0), ..Default::default() };
        tree.new_leaf(style).unwrap()
    }
    let cases: [(&str, fn(&mut TaffyTree<()>) -> (Style, Vec<NodeId>), f32, Option<f32>); 11] = [
        ("an item that wraps its lines", |tree| {
            let items: Vec<_> = (0..4)
                .map(|_| tree.new_leaf(Style { size: length(40.0), flex_shrink: 0.0, ..Default::default() }).unwrap())
                .collect();
            let wrap = tree.new_with_children(Style {
                flex_direction: FlexDirection::Column,
                flex_wrap: FlexWrap::Wrap,
                max_size: Size { width: auto(), height: length(80.0) },
                ..Default::default()
            }, &items).unwrap();
            (Style::default(), vec![wrap])
        }, 40.0, None),
        ("a keyword width under a fit-content maximum", |tree| {
            let text = tree.new_leaf_with_context(Style {
                size: Size { width: Dimension::max_content(), height: auto() },
                max_size: Size { width: Dimension::fit_content(), height: auto() },
                ..Default::default()
            }, ()).unwrap();
            (Style::default(), vec![text])
        }, 40.0, None),
        ("a keyword minimum width over a definite height", |tree| {
            let square = square(tree, percent(1.0));
            let item = block(tree, Style {
                size: Size { width: length(10.0), height: length(100.0) },
                min_size: Size { width: Dimension::min_content(), height: auto() },
                ..Default::default()
            }, &[square]);
            (Style::default(), vec![item])
        }, 100.0, None),
        ("a height its bounds fix", |tree| {
            let square = square(tree, percent(1.0));
            let item = block(tree, Style {
                min_size: Size { width: auto(), height: length(100.0) },
                max_size: Size { width: auto(), height: length(100.0) },
                ..Default::default()
            }, &[square]);
            (Style::default(), vec![item])
        }, 0.0, None),
        ("a stretched height", |tree| {
            let square = square(tree, percent(1.0));
            let stretched = Style { size: Size { width: auto(), height: Dimension::stretch() }, ..Default::default() };
            let item = block(tree, stretched, &[square]);
            (Style { size: Size { width: auto(), height: length(200.0) }, ..Default::default() }, vec![item])
        }, 200.0, None),
        ("a grown height", |tree| {
            let square = square(tree, percent(1.0));
            let item = block(tree, Style { flex_grow: 1.0, ..Default::default() }, &[square]);
            (Style { size: Size { width: auto(), height: length(200.0) }, ..Default::default() }, vec![item])
        }, 200.0, Some(0.0)),
        ("a flex basis that stretches a ratio", |tree| {
            let square = tree.new_leaf(Style { aspect_ratio: Some(1.0), ..Default::default() }).unwrap();
            let based = Style { flex_basis: length(100.0), flex_shrink: 0.0, ..Default::default() };
            let row = tree.new_with_children(based, &[square]).unwrap();
            (Style::default(), vec![row])
        }, 100.0, Some(0.0)),
        ("a grid whose row sizes a ratio", |tree| {
            let cell = tree.new_leaf(Style { size: Size { width: zero(), height: length(40.0) }, ..Default::default() }).unwrap();
            let square = tree.new_leaf(Style { aspect_ratio: Some(1.0), ..Default::default() }).unwrap();
            let grid = tree.new_with_children(Style {
                display: Display::Grid,
                rare: crate::style::RareStyle {
                    grid_template_columns: vec![auto(), auto()],
                    grid_template_rows: vec![percent(1.0)],
                    ..crate::style::RareStyle::DEFAULT
                }
                .into(),
                ..Default::default()
            }, &[cell, square]).unwrap();
            (Style::default(), vec![grid])
        }, 40.0, None),
        ("a leaf's percentage height", |tree| {
            let text = tree.new_leaf_with_context(Style { size: Size { width: auto(), height: percent(1.0) }, ..Default::default() }, ()).unwrap();
            (Style { size: Size { width: auto(), height: length(200.0) }, ..Default::default() }, vec![text])
        }, 100.0, None),
        ("a growing leaf", |tree| {
            let text = tree.new_leaf_with_context(Style { flex_grow: 1.0, ..Default::default() }, ()).unwrap();
            (Style { size: Size { width: auto(), height: length(200.0) }, ..Default::default() }, vec![text])
        }, 100.0, None),
        ("a leaf's flex basis", |tree| {
            let text = tree.new_leaf_with_context(Style { flex_basis: length(120.0), ..Default::default() }, ()).unwrap();
            (Style::default(), vec![text])
        }, 60.0, None),
    ];
    let mut failures = Vec::new();
    for (name, build, expected, chrome) in cases {
        let mut tree = TaffyTree::<()>::new();
        let (style, items) = build(&mut tree);
        let column = tree.new_with_children(Style {
            flex_direction: FlexDirection::Column,
            size: Size { width: Dimension::min_content(), ..style.size },
            ..style
        }, &items).unwrap();
        let root = block(&mut tree, Style { size: length(500.0), ..Default::default() }, &[column]);
        tree.compute_layout_with_measure(root, Size::MAX_CONTENT, measure).unwrap();
        let width = tree.layout(column).unwrap().size.width;
        if width != expected {
            let chrome = chrome.unwrap_or(expected);
            failures.push(std::format!("{name}: {width}, the flex algorithm's {expected}, Chrome's {chrome}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// EXACT PATCH 84: a column's intrinsic width asked alone is the same after a two-axis answer as before it. Here
// the two differ: the flex algorithm resolves the square's percentage height against its row's content height.
#[test]
fn a_column_s_intrinsic_width_does_not_depend_on_the_axes_asked_first() {
    let mut tree = TaffyTree::<()>::new();
    let tall = tree.new_leaf(Style { size: Size { width: auto(), height: length(20.0) }, ..Default::default() }).unwrap();
    let square = tree.new_with_children(Style {
        flex_direction: FlexDirection::Column,
        size: Size { width: auto(), height: percent(1.0) },
        aspect_ratio: Some(1.0),
        ..Default::default()
    }, &[tall]).unwrap();
    let row = tree.new_with_children(Style::default(), &[square]).unwrap();
    let column_style = Style { flex_direction: FlexDirection::Column, ..Default::default() };
    let column = tree.new_with_children(column_style, &[row]).unwrap();
    let width = |tree: &mut TaffyTree<()>| {
        let space = Size::MIN_CONTENT;
        tree.as_layout_tree().measure_child_size(
            column, Size::NONE, Size::NONE, space, SizingMode::InherentSize, crate::AbsoluteAxis::Horizontal, Line::FALSE,
        )
    };
    let alone = width(&mut tree);
    tree.mark_dirty(column).unwrap();
    let both = tree.as_layout_tree().measure_child_size_both(
        column, Size::NONE, Size::NONE, Size::MIN_CONTENT, SizingMode::InherentSize, Line::FALSE,
    ).width;
    assert_eq!((alone, both, width(&mut tree)), (0.0, 20.0, 0.0));
}

// EXACT PATCH 93: a single-line row's intrinsic width, taken from its items' contributions, is the width the flex
// algorithm lays it out at under the same constraint: the outer contributions, a width floored by padding and border,
// a nested row's measured width, a minimum width, the gaps, and neither an absolutely positioned nor a hidden child.
#[test]
fn a_row_s_intrinsic_width_is_the_sum_of_its_item_contributions() {
    let mut tree = TaffyTree::<()>::new();
    let leaf = |tree: &mut TaffyTree<()>, style: Style| tree.new_leaf(style).unwrap();
    let narrow = leaf(&mut tree, Style {
        size: Size { width: length(30.0), height: length(10.0) },
        margin: crate::geometry::Rect { right: length(5.0), ..zero() },
        ..Default::default()
    });
    let padded = leaf(&mut tree, Style {
        size: Size { width: length(4.0), height: length(10.0) },
        padding: crate::geometry::Rect { left: length(10.0), right: length(10.0), ..zero() },
        ..Default::default()
    });
    let content = leaf(&mut tree, Style { size: Size { width: length(25.0), height: length(10.0) }, ..Default::default() });
    let nested = tree.new_with_children(Style {
        margin: crate::geometry::Rect { left: length(3.0), ..zero() },
        ..Default::default()
    }, &[content]).unwrap();
    let bounded = leaf(&mut tree, Style { min_size: Size { width: length(60.0), height: auto() }, ..Default::default() });
    let absolute = leaf(&mut tree, Style {
        position: Position::Absolute,
        size: Size { width: length(500.0), height: length(10.0) },
        ..Default::default()
    });
    let hidden = leaf(&mut tree, Style {
        display: Display::None,
        size: Size { width: length(400.0), height: length(10.0) },
        ..Default::default()
    });
    let row = tree.new_with_children(Style {
        gap: Size { width: length(7.0), height: zero() },
        padding: crate::geometry::Rect { left: length(2.0), right: length(2.0), ..zero() },
        border: crate::geometry::Rect { left: length(1.0), right: length(1.0), ..zero() },
        ..Default::default()
    }, &[narrow, padded, nested, bounded, absolute, hidden]).unwrap();
    for space in [Size::MIN_CONTENT, Size::MAX_CONTENT] {
        tree.mark_dirty(row).unwrap();
        let probed = tree.as_layout_tree().measure_child_size(
            row, Size::NONE, Size::NONE, space, SizingMode::ContentSize, crate::AbsoluteAxis::Horizontal, Line::FALSE,
        );
        tree.mark_dirty(row).unwrap();
        tree.compute_layout(row, space).unwrap();
        assert_eq!((probed, tree.layout(row).unwrap().size.width), (170.0, 170.0), "{space:?}");
    }
}

// EXACT PATCH 93: a row's width asked alone is its main size, which the flex algorithm finds before it sizes any
// item's height, so an item whose width could read its height reads the same one on both paths. Each tree is a row
// at `width: min-content` and `max-content` in a 500px block 300px tall and of an automatic height; `expected` is
// the flex algorithm's width in each of those four, found without this patch.
#[test]
fn a_row_s_intrinsic_width_reads_its_items_heights_as_the_flex_algorithm_does() {
    use crate::tree::{LayoutInput, LayoutOutput};
    // As in `a_column_whose_items_could_read_their_heights_keeps_the_flex_algorithm`: `aaaa bbbb`, 40 wide on two
    // lines or 90 on one, and half its height wide given a height of 100 or more.
    fn measure(input: LayoutInput, _: NodeId, text: Option<&mut ()>, style: &Style) -> LayoutOutput {
        let text = text.is_some();
        crate::compute::compute_leaf_layout(input, style, |_, _| 0.0, |known, available| {
            if !text {
                return Size::ZERO;
            }
            let tall = known.height.filter(|height| *height >= 100.0).map(|height| height / 2.0);
            let width = known.width.or(tall).unwrap_or(match available.width {
                AvailableSpace::MaxContent => 90.0,
                AvailableSpace::Definite(width) if width >= 90.0 => 90.0,
                _ => 40.0,
            });
            Size { width, height: known.height.unwrap_or(if width >= 90.0 { 10.0 } else { 20.0 }) }
        })
    }
    fn block(tree: &mut TaffyTree<()>, style: Style, children: &[NodeId]) -> NodeId {
        tree.new_with_children(Style { display: Display::Block, ..style }, children).unwrap()
    }
    fn square(tree: &mut TaffyTree<()>) -> NodeId {
        let style = Style { size: Size { width: auto(), height: percent(1.0) }, aspect_ratio: Some(1.0), ..Default::default() };
        tree.new_leaf(style).unwrap()
    }
    fn text(tree: &mut TaffyTree<()>, style: Style) -> NodeId {
        tree.new_leaf_with_context(style, ()).unwrap()
    }
    fn tall(height: f32) -> Size<Dimension> {
        Size { width: auto(), height: length(height) }
    }
    let cases: [(&str, fn(&mut TaffyTree<()>) -> (Style, Vec<NodeId>), [f32; 4]); 13] = [
        ("a stretched leaf", |tree| (Style::default(), vec![text(tree, Style::default())]), [40.0, 40.0, 90.0, 90.0]),
        ("a leaf's height", |tree| (Style::default(), vec![text(tree, Style { size: tall(200.0), ..Default::default() })]), [100.0; 4]),
        ("a leaf's percentage height", |tree| {
            (Style::default(), vec![text(tree, Style { size: Size { width: auto(), height: percent(1.0) }, ..Default::default() })])
        }, [40.0, 40.0, 90.0, 90.0]),
        ("a leaf's height its bounds fix", |tree| {
            (Style::default(), vec![text(tree, Style { min_size: tall(200.0), max_size: tall(200.0), ..Default::default() })])
        }, [40.0, 40.0, 90.0, 90.0]),
        ("a growing leaf", |tree| (Style::default(), vec![text(tree, Style { flex_grow: 1.0, ..Default::default() })]), [40.0, 40.0, 90.0, 90.0]),
        ("a stretched leaf in a row its bounds fix", |tree| {
            (Style { min_size: tall(200.0), max_size: tall(200.0), ..Default::default() }, vec![text(tree, Style::default())])
        }, [40.0, 40.0, 90.0, 90.0]),
        ("an item's height under a ratio", |tree| {
            let square = square(tree);
            (Style::default(), vec![block(tree, Style { size: tall(200.0), ..Default::default() }, &[square])])
        }, [200.0; 4]),
        ("an item's height its bounds fix, under a ratio", |tree| {
            let square = square(tree);
            (Style::default(), vec![block(tree, Style { min_size: tall(200.0), max_size: tall(200.0), ..Default::default() }, &[square])])
        }, [200.0; 4]),
        ("a border-box height under a ratio", |tree| {
            let square = square(tree);
            let padding = crate::geometry::Rect { top: length(20.0), bottom: length(20.0), ..zero() };
            let item = Style { size: tall(200.0), box_sizing: BoxSizing::BorderBox, padding, ..Default::default() };
            (Style::default(), vec![block(tree, item, &[square])])
        }, [160.0; 4]),
        ("a stretched item over a ratio", |tree| {
            let square = square(tree);
            (Style::default(), vec![block(tree, Style::default(), &[square])])
        }, [0.0; 4]),
        ("a nested wrapping column", |tree| {
            let items: Vec<_> = (0..4)
                .map(|_| tree.new_leaf(Style { size: length(40.0), flex_shrink: 0.0, ..Default::default() }).unwrap())
                .collect();
            let wrap = tree.new_with_children(Style {
                flex_direction: FlexDirection::Column,
                flex_wrap: FlexWrap::Wrap,
                max_size: tall(80.0),
                ..Default::default()
            }, &items).unwrap();
            (Style::default(), vec![wrap])
        }, [80.0; 4]),
        ("a grid whose row sizes a ratio", |tree| {
            let cell = tree.new_leaf(Style { size: Size { width: zero(), height: length(40.0) }, ..Default::default() }).unwrap();
            let square = tree.new_leaf(Style { aspect_ratio: Some(1.0), ..Default::default() }).unwrap();
            let grid = tree.new_with_children(Style {
                display: Display::Grid,
                rare: crate::style::RareStyle {
                    grid_template_columns: vec![auto(), auto()],
                    grid_template_rows: vec![percent(1.0)],
                    ..crate::style::RareStyle::DEFAULT
                }
                .into(),
                ..Default::default()
            }, &[cell, square]).unwrap();
            (Style::default(), vec![grid])
        }, [0.0; 4]),
        ("a column whose height grows a leaf", |tree| {
            let text = text(tree, Style { flex_grow: 1.0, ..Default::default() });
            let column = Style { flex_direction: FlexDirection::Column, size: tall(200.0), ..Default::default() };
            (Style::default(), vec![tree.new_with_children(column, &[text]).unwrap()])
        }, [100.0; 4]),
    ];
    let mut failures = Vec::new();
    for (name, build, expected) in cases {
        let mut widths = [0.0; 4];
        for (i, (keyword, height)) in [Dimension::min_content(), Dimension::max_content()]
            .into_iter()
            .flat_map(|keyword| [(keyword, length(300.0)), (keyword, auto())])
            .enumerate()
        {
            let mut tree = TaffyTree::<()>::new();
            let (style, items) = build(&mut tree);
            let row = tree.new_with_children(Style { size: Size { width: keyword, ..style.size }, ..style }, &items).unwrap();
            let root = block(&mut tree, Style { size: Size { width: length(500.0), height }, ..Default::default() }, &[row]);
            tree.compute_layout_with_measure(root, Size::MAX_CONTENT, measure).unwrap();
            widths[i] = tree.layout(row).unwrap().size.width;
        }
        if widths != expected {
            failures.push(std::format!("{name}: {widths:?}, the flex algorithm's {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
