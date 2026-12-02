//! Taffy patch 97: a box's content minimum (`RareStyle::content_min_size`)
//! holds its content box at least that large whatever its `box_sizing`, with
//! the padding and border layout resolves around it, a percentage of the
//! containing block's width included. The box under test (`boxed`) is
//! `border-box` and 10 points tall, with 10% top padding, 20 points of its
//! 200-point-wide parent, and a 31-point content minimum: it is 51 tall in
//! every formatting context, as an item and as a container.

use taffy::prelude::*;

const PARENT_WIDTH: f32 = 200.0;
const CONTENT_MIN: f32 = 31.0;
const PADDING: f32 = 20.0;

fn boxed(position: Position) -> Style {
    let mut style = Style {
        box_sizing: BoxSizing::BorderBox,
        position,
        size: Size {
            width: Dimension::auto(),
            height: length(10.0),
        },
        padding: Rect {
            top: percent(0.1),
            ..Rect::zero()
        },
        ..Style::default()
    };
    style.rare.content_min_size = Size {
        width: None,
        height: Some(CONTENT_MIN),
    };
    style
}

/// The height of a `boxed` box at `position` in a parent laid out as
/// `display`, as a leaf or as a container of one 5-point-tall leaf.
fn height(display: Display, position: Position, container: bool) -> f32 {
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let style = boxed(position);
    let node = if container {
        let inner = tree
            .new_leaf(Style {
                size: Size {
                    width: Dimension::auto(),
                    height: length(5.0),
                },
                ..Style::default()
            })
            .unwrap();
        tree.new_with_children(style, &[inner]).unwrap()
    } else {
        tree.new_leaf(style).unwrap()
    };
    let parent = tree
        .new_with_children(
            Style {
                display,
                // The containing block of an absolute box
                position: Position::Relative,
                flex_direction: FlexDirection::Column,
                size: Size {
                    width: length(PARENT_WIDTH),
                    height: Dimension::auto(),
                },
                ..Style::default()
            },
            &[node],
        )
        .unwrap();
    tree.compute_layout(parent, Size::MAX_CONTENT).unwrap();
    tree.layout(node).unwrap().size.height
}

#[test]
fn a_content_minimum_holds_the_content_box_in_every_context() {
    for display in [Display::Flex, Display::Block, Display::Grid] {
        for position in [Position::Relative, Position::Absolute] {
            for container in [false, true] {
                assert_eq!(
                    height(display, position, container),
                    CONTENT_MIN + PADDING,
                    "{display:?}, {position:?}, container: {container}"
                );
            }
        }
    }
}

#[test]
fn a_content_minimum_holds_a_root_and_a_flex_line() {
    // The root, whose percentage padding is of the space it is offered
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let root = tree.new_leaf(boxed(Position::Relative)).unwrap();
    tree.compute_layout(
        root,
        Size {
            width: AvailableSpace::Definite(PARENT_WIDTH),
            height: AvailableSpace::MaxContent,
        },
    )
    .unwrap();
    assert_eq!(
        tree.layout(root).unwrap().size.height,
        CONTENT_MIN + PADDING
    );

    // A row item 50 wide with 5 points of padding at each side, whose content box is at least 80 wide
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let mut style = Style {
        box_sizing: BoxSizing::BorderBox,
        flex_shrink: 1.0,
        size: Size {
            width: length(50.0),
            height: length(10.0),
        },
        padding: Rect {
            left: length(5.0),
            right: length(5.0),
            top: zero(),
            bottom: zero(),
        },
        ..Style::default()
    };
    style.rare.content_min_size = Size {
        width: Some(80.0),
        height: None,
    };
    let item = tree.new_leaf(style).unwrap();
    let row = tree
        .new_with_children(
            Style {
                size: Size {
                    width: length(60.0),
                    height: Dimension::auto(),
                },
                ..Style::default()
            },
            &[item],
        )
        .unwrap();
    tree.compute_layout(row, Size::MAX_CONTENT).unwrap();
    assert_eq!(tree.layout(item).unwrap().size.width, 90.0);
}

#[test]
fn a_content_minimum_is_of_the_content_box_in_either_sizing() {
    // A `content-box` box 40 tall clears a 31-point minimum and keeps its height; at 10 tall it takes the minimum
    for (given, content) in [(40.0, 40.0), (10.0, CONTENT_MIN)] {
        let mut tree: TaffyTree<()> = TaffyTree::new();
        let mut style = boxed(Position::Relative);
        style.box_sizing = BoxSizing::ContentBox;
        style.size.height = length(given);
        let node = tree.new_leaf(style).unwrap();
        let parent = tree
            .new_with_children(
                Style {
                    flex_direction: FlexDirection::Column,
                    size: Size {
                        width: length(PARENT_WIDTH),
                        height: Dimension::auto(),
                    },
                    ..Style::default()
                },
                &[node],
            )
            .unwrap();
        tree.compute_layout(parent, Size::MAX_CONTENT).unwrap();
        assert_eq!(tree.layout(node).unwrap().size.height, content + PADDING);
    }
}
