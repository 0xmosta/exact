//! A change inside an absolutely positioned box replays at its containing
//! block (`absolute.rs`): a step strip's cells (`flex: 1`, `position:
//! relative`, so their row asks their content's sizes) gain and lose a
//! playhead dot. Each case compares every frame and scroll extent, bit for
//! bit, with a fresh engine.
use crate::{Kernel, MonospaceMeasurer, NodeType, Offer, Op, StyleId, StyleProps};
use crate::{StyleValue, ViewId};

const OFFER: Offer = Offer {
    width: crate::AxisOffer::Definite(402.0),
    height: crate::AxisOffer::Definite(874.0),
};

fn style(id: ViewId, rows: &[(StyleId, StyleValue)]) -> Op {
    let mut patch = StyleProps::default();
    for (row, value) in rows {
        patch.set_dynamic(*row, value).unwrap();
    }
    Op::SetStyle {
        id,
        patch: Box::new(patch),
    }
}
fn text(s: &str) -> StyleValue<'_> {
    StyleValue::Text(s.into())
}

/// A page (1) holding a strip (2) of sixteen cells (10..26), each with a
/// light (30..46) in flow.
struct Strip {
    k: Kernel,
    batch: u64,
    /// The roots laid out, in order.
    roots: Vec<ViewId>,
}

impl Strip {
    fn new() -> Strip {
        let k = Kernel::with_monospace();
        let mut ops = vec![
            Op::CreateView {
                id: 1,
                node_type: NodeType::View,
            },
            Op::CreateView {
                id: 2,
                node_type: NodeType::View,
            },
            style(
                2,
                &[
                    (StyleId::Display, text("flex")),
                    (StyleId::FlexDirection, text("row")),
                    (StyleId::ColumnGap, StyleValue::Number(4.0)),
                ],
            ),
        ];
        for cell in 10..26 {
            ops.push(Op::CreateView {
                id: cell,
                node_type: NodeType::View,
            });
            ops.push(style(
                cell,
                &[
                    (StyleId::Display, text("flex")),
                    (StyleId::FlexDirection, text("column")),
                    (StyleId::AlignItems, text("center")),
                    (StyleId::FlexGrow, StyleValue::Number(1.0)),
                    (StyleId::Height, StyleValue::Number(22.0)),
                    (StyleId::PositionType, text("relative")),
                ],
            ));
            ops.push(Op::CreateView {
                id: cell + 20,
                node_type: NodeType::View,
            });
            ops.push(style(
                cell + 20,
                &[
                    (StyleId::Width, StyleValue::Number(5.0)),
                    (StyleId::Height, StyleValue::Number(5.0)),
                ],
            ));
            ops.push(Op::SetChildren {
                id: cell,
                children: vec![cell + 20],
            });
        }
        ops.push(Op::SetChildren {
            id: 2,
            children: (10..26).collect(),
        });
        ops.push(Op::SetChildren {
            id: 1,
            children: vec![2],
        });
        ops.push(Op::AttachRoot { id: 1 });
        let mut strip = Strip {
            k,
            batch: 1,
            roots: vec![1],
        };
        strip.apply(&ops);
        strip
    }

    /// A playhead dot `id` in `cell`, `left` from its edge.
    fn dot(&mut self, id: ViewId, cell: ViewId, left: f64) -> Vec<Op> {
        vec![
            Op::CreateView {
                id,
                node_type: NodeType::View,
            },
            style(
                id,
                &[
                    (StyleId::PositionType, text("absolute")),
                    (StyleId::Top, StyleValue::Number(3.0)),
                    (StyleId::Left, StyleValue::Number(left)),
                    (StyleId::Width, StyleValue::Number(5.6)),
                    (StyleId::Height, StyleValue::Number(5.6)),
                ],
            ),
            Op::SetChildren {
                id: cell,
                children: vec![cell + 20, id],
            },
        ]
    }

    fn apply(&mut self, ops: &[Op]) {
        self.batch += 1;
        self.k.apply(0, self.batch, ops).unwrap();
        let mut fresh = self.k.rehydrate(Box::new(MonospaceMeasurer::default()));
        for root in &self.roots {
            self.k.compute_layout(*root, OFFER).unwrap();
            fresh.compute_layout(*root, OFFER).unwrap();
        }
        let (a, b) = (self.k.arena(), fresh.arena());
        for slot in a.iter_live() {
            let id = a.local_id(slot);
            let other = b.slot_of(id).unwrap();
            assert!(a.frame(slot).bits_eq(b.frame(other)), "frame of {id}");
            let bits = |(w, h): (f32, f32)| (w.to_bits(), h.to_bits());
            assert_eq!(
                bits(a.content(slot)),
                bits(b.content(other)),
                "scroll extent of {id}"
            );
        }
    }

    fn held(&self) -> usize {
        self.k.tree().boundary_replays
    }

    /// The replays that kept their flow and placed what changed alone.
    fn placed(&self) -> usize {
        self.k.tree().absolute.placed_alone
    }
}

#[test]
fn a_dot_made_moved_and_dropped_lays_out_only_its_cells() {
    let mut strip = Strip::new();
    let ops = strip.dot(100, 12, 3.0);
    strip.apply(&ops);
    assert_eq!(strip.held(), 1, "made in one cell");
    assert_eq!(strip.placed(), 1, "its flow kept");
    // Moved: dropped from one cell, made in the next.
    let mut ops = vec![
        Op::SetChildren {
            id: 12,
            children: vec![32],
        },
        Op::DestroyView { id: 100 },
    ];
    ops.extend(strip.dot(101, 13, 3.0));
    strip.apply(&ops);
    assert_eq!(strip.held(), 2, "one replay per cell");
    assert_eq!(strip.placed(), 2);
    // Its own inset moves.
    strip.apply(&[style(101, &[(StyleId::Left, StyleValue::Number(6.0))])]);
    assert_eq!((strip.held(), strip.placed()), (1, 1));
}

/// A wrapping row (2) of fixed 17 by 17 cells (10..14) that clip, each a
/// column with `cell` rows holding a 5 by 3 bar (30..34).
fn cells(cell: &[(StyleId, StyleValue<'static>)]) -> Strip {
    let mut ops = vec![
        Op::CreateView {
            id: 1,
            node_type: NodeType::View,
        },
        Op::CreateView {
            id: 2,
            node_type: NodeType::View,
        },
        style(
            2,
            &[
                (StyleId::Display, text("flex")),
                (StyleId::FlexDirection, text("row")),
                (StyleId::FlexWrap, text("wrap")),
            ],
        ),
    ];
    for id in 10..14 {
        let mut rows = vec![
            (StyleId::Display, text("flex")),
            (StyleId::FlexDirection, text("column")),
            (StyleId::Width, StyleValue::Number(17.0)),
            (StyleId::Height, StyleValue::Number(17.0)),
            (StyleId::OverflowX, text("hidden")),
            (StyleId::OverflowY, text("hidden")),
        ];
        rows.extend_from_slice(cell);
        ops.extend([
            Op::CreateView {
                id,
                node_type: NodeType::View,
            },
            Op::CreateView {
                id: id + 20,
                node_type: NodeType::View,
            },
            style(id, &rows),
            style(
                id + 20,
                &[
                    (StyleId::Width, StyleValue::Number(5.0)),
                    (StyleId::Height, StyleValue::Number(3.0)),
                ],
            ),
            Op::SetChildren {
                id,
                children: vec![id + 20],
            },
        ]);
    }
    ops.extend([
        Op::SetChildren {
            id: 2,
            children: (10..14).collect(),
        },
        Op::SetChildren {
            id: 1,
            children: vec![2],
        },
        Op::AttachRoot { id: 1 },
    ]);
    let mut grid = Strip {
        k: Kernel::with_monospace(),
        batch: 1,
        roots: vec![1],
    };
    grid.apply(&ops);
    grid
}

/// A cell's bar (an item of its single-line column) resized across the
/// column keeps the cell's flow: placed alone (Taffy's patch 96), under each
/// alignment and with a margin. In a row, the first item resized moves the
/// row's baseline. A bar that bounds its width, one resized along the
/// column, or a cell that wraps, is laid out whole.
#[test]
fn an_item_resized_across_its_line_is_placed_alone() {
    let wide = |w: f64| style(31, &[(StyleId::Width, StyleValue::Number(w))]);
    for align in ["center", "flex-start", "flex-end", "stretch", "end"] {
        let mut grid = cells(&[(StyleId::AlignItems, text(align))]);
        grid.apply(&[style(31, &[(StyleId::MarginLeft, StyleValue::Number(1.5))])]);
        grid.apply(&[wide(9.0)]);
        assert_eq!((grid.held(), grid.placed()), (1, 1), "{align}");
    }
    // A relative bar in a positioned cell whose end padding its scroll
    // extent reaches, then a dot made in it, placed by the same replay.
    let mut grid = cells(&[
        (StyleId::PositionType, text("relative")),
        (StyleId::PaddingRight, StyleValue::Number(1.0)),
        (StyleId::PaddingBottom, StyleValue::Number(2.0)),
    ]);
    let relative = [
        (StyleId::PositionType, text("relative")),
        (StyleId::Top, StyleValue::Number(1.0)),
    ];
    grid.apply(&[style(31, &relative)]);
    grid.apply(&[wide(19.0)]);
    assert_eq!(grid.placed(), 1, "a scroll container");
    let ops = grid.dot(100, 11, 3.0);
    grid.apply(&ops);
    assert_eq!(grid.placed(), 1, "a dot in it");
    let mut grid = cells(&[
        (StyleId::FlexDirection, text("row")),
        (StyleId::AlignItems, text("flex-end")),
    ]);
    grid.apply(&[style(31, &[(StyleId::Height, StyleValue::Number(9.0))])]);
    assert_eq!(grid.placed(), 1, "the first item, the row's baseline");
    let mut grid = cells(&[]);
    grid.apply(&[style(31, &[(StyleId::MinWidth, StyleValue::Number(2.0))])]);
    grid.apply(&[wide(9.0)]);
    assert_eq!(grid.placed(), 0, "a bounded width");
    let mut grid = cells(&[(StyleId::FlexWrap, text("wrap"))]);
    grid.apply(&[wide(9.0)]);
    assert_eq!(grid.placed(), 0, "a wrapping cell");
    let mut grid = cells(&[]);
    grid.apply(&[style(31, &[(StyleId::Height, StyleValue::Number(9.0))])]);
    assert_eq!(grid.placed(), 0, "along its line");
}

/// A box its insets alone move keeps its layout: the page places it again
/// and lays out no leaf anew. A box whose `auto` inset becomes a length is
/// laid out again (Taffy's flexbox reads which insets are `auto`).
#[test]
fn a_box_moved_by_its_insets_is_placed_not_laid_out_again() {
    let mut strip = Strip::new();
    let mut ops = strip.dot(100, 1, 3.0);
    ops[2] = Op::SetChildren {
        id: 1,
        children: vec![2, 100],
    };
    strip.apply(&ops);
    let leaves = strip.k.tree().work.1;
    let moved = [
        (StyleId::Left, StyleValue::Number(6.0)),
        (StyleId::Top, StyleValue::Number(4.0)),
    ];
    strip.apply(&[style(100, &moved)]);
    assert_eq!(strip.k.tree().work.1, leaves, "nothing is measured again");
    strip.apply(&[style(100, &[(StyleId::Bottom, StyleValue::Number(1.0))])]);
    assert!(strip.k.tree().work.1 > leaves);
}

/// A change under the second of two roots waits for that root's layout.
#[test]
fn a_dot_under_a_second_root_stays_local() {
    let mut strip = Strip::new();
    strip.roots = vec![300, 1];
    strip.apply(&[
        Op::CreateView {
            id: 300,
            node_type: NodeType::View,
        },
        Op::AttachRoot { id: 300 },
    ]);
    let ops = strip.dot(100, 12, 3.0);
    strip.apply(&ops);
    assert_eq!(strip.held(), 1);
}

#[test]
fn what_the_block_s_ancestors_read_lays_out_from_the_root() {
    // A dot that reaches past its cell moves the strip's scroll extent.
    let mut strip = Strip::new();
    let ops = strip.dot(100, 25, 40.0);
    strip.apply(&ops);
    assert_eq!(strip.held(), 0);
    // An in-flow child changes the cell's own content.
    let mut strip = Strip::new();
    strip.apply(&[style(32, &[(StyleId::Width, StyleValue::Number(30.0))])]);
    assert_eq!(strip.held(), 0);
    // A dot made in a cell whose light is resized in the same batch.
    let mut strip = Strip::new();
    let mut ops = strip.dot(100, 12, 3.0);
    ops.push(style(32, &[(StyleId::Width, StyleValue::Number(30.0))]));
    strip.apply(&ops);
    assert_eq!(strip.held(), 0);
    // The dot joins the flow.
    let mut strip = Strip::new();
    let ops = strip.dot(100, 12, 3.0);
    strip.apply(&ops);
    strip.apply(&[style(100, &[(StyleId::PositionType, text("relative"))])]);
    assert_eq!(strip.held(), 0);
    // A block cell: margins inside it may collapse through it.
    let mut strip = Strip::new();
    strip.apply(&[style(12, &[(StyleId::Display, text("block"))])]);
    let ops = strip.dot(100, 12, 3.0);
    strip.apply(&ops);
    assert_eq!(strip.held(), 0);
    // A static cell does not contain the dot: the strip's page does.
    let mut strip = Strip::new();
    strip.apply(&[style(12, &[(StyleId::PositionType, text("static"))])]);
    let ops = strip.dot(100, 12, 3.0);
    strip.apply(&ops);
    assert_eq!(strip.held(), 0);
}

/// A page (1) holding a bar (3) in flow and a canvas (2), `position:
/// relative` and 200 by 100 with `rows`, of four 10 by 10 boxes (100..104)
/// at `left` and `top` lengths.
fn canvas(rows: &[(StyleId, StyleValue<'static>)]) -> Strip {
    let mut strip = Strip {
        k: Kernel::with_monospace(),
        batch: 1,
        roots: vec![1],
    };
    let view = |id| Op::CreateView {
        id,
        node_type: NodeType::View,
    };
    let mut ops = vec![view(1), view(2), view(3)];
    ops.push(style(3, &[(StyleId::Height, StyleValue::Number(10.0))]));
    let mut own = vec![
        (StyleId::PositionType, text("relative")),
        (StyleId::Width, StyleValue::Number(200.0)),
        (StyleId::Height, StyleValue::Number(100.0)),
    ];
    own.extend_from_slice(rows);
    ops.push(style(2, &own));
    for id in 100..104 {
        ops.push(view(id));
        let at = (id - 100) as f64 * 20.0;
        ops.push(style(
            id,
            &[
                (StyleId::PositionType, text("absolute")),
                (StyleId::Left, StyleValue::Number(at)),
                (StyleId::Top, StyleValue::Number(at)),
                (StyleId::Width, StyleValue::Number(10.0)),
                (StyleId::Height, StyleValue::Number(10.0)),
                (StyleId::MarginLeft, StyleValue::Number(0.3)),
                (StyleId::MarginTop, StyleValue::Number(0.7)),
            ],
        ));
    }
    ops.push(Op::SetChildren {
        id: 2,
        children: (100..104).collect(),
    });
    ops.push(Op::SetChildren {
        id: 1,
        children: vec![3, 2],
    });
    ops.push(Op::AttachRoot { id: 1 });
    strip.apply(&ops);
    strip
}

fn at(id: ViewId, left: f64, top: f64) -> Op {
    style(
        id,
        &[
            (StyleId::Left, StyleValue::Number(left)),
            (StyleId::Top, StyleValue::Number(top)),
        ],
    )
}

/// Boxes moved by their insets alone are placed without their canvas's
/// layout (no replay of it), wherever they go: past its edge, its scroll
/// extent grows as a layout's would. A border moves their origin, a
/// scroll container's end padding extends its extent.
#[test]
fn boxes_moved_alone_are_placed_without_their_block() {
    for rows in [
        vec![
            (StyleId::OverflowX, text("hidden")),
            (StyleId::OverflowY, text("hidden")),
        ],
        vec![
            (StyleId::OverflowX, text("scroll")),
            (StyleId::OverflowY, text("scroll")),
            (StyleId::PaddingRight, StyleValue::Number(7.0)),
            (StyleId::PaddingBottom, StyleValue::Number(5.0)),
            (StyleId::BorderWidthLeft, StyleValue::Number(3.0)),
            (StyleId::BorderWidthTop, StyleValue::Number(2.0)),
            (StyleId::BorderStyleLeft, text("solid")),
            (StyleId::BorderStyleTop, text("solid")),
        ],
    ] {
        let mut canvas = canvas(&rows);
        canvas.apply(&[at(100, 0.2, 0.1), at(101, 30.0, 1.0)]);
        assert_eq!(canvas.held(), 0, "the canvas is not laid out");
        canvas.apply(&[at(102, 195.0, 97.0), at(103, -4.0, 300.0)]);
        assert_eq!(canvas.held(), 0);
        canvas.apply(&[at(102, 1.0, 1.0), at(103, 2.0, 2.0)]);
        // Its parent's next layout reads the extent its cache now holds.
        canvas.apply(&[style(3, &[(StyleId::Height, StyleValue::Number(12.0))])]);
        canvas.apply(&[at(101, 250.0, 1.0)]);
        canvas.apply(&[style(3, &[(StyleId::Height, StyleValue::Number(10.0))])]);
    }
}

/// A canvas whose overflow is visible: a box moved inside it moves no
/// ancestor's extent, one moved past its edge moves the page's, which the
/// page's layout then reads.
#[test]
fn a_visible_canvas_whose_reach_changes_is_laid_out() {
    let mut canvas = canvas(&[]);
    canvas.apply(&[at(100, 50.0, 50.0)]);
    canvas.apply(&[at(101, 400.0, 2.0)]);
    canvas.apply(&[at(101, 300.0, 600.0)]);
    canvas.apply(&[at(101, 3.0, 3.0)]);
}

/// What the absolute pass reads besides insets that are lengths, or a
/// change beside the move, lays the canvas out: each frame is still a
/// fresh engine's.
#[test]
fn moves_the_absolute_pass_reads_more_of_lay_the_canvas_out() {
    let hidden = [
        (StyleId::OverflowX, text("hidden")),
        (StyleId::OverflowY, text("hidden")),
    ];
    let cases: Vec<Vec<Op>> = vec![
        vec![style(100, &[(StyleId::Left, StyleValue::Percent(10.0))])],
        vec![style(
            100,
            &[
                (StyleId::Left, StyleValue::Auto),
                (StyleId::Right, StyleValue::Number(4.0)),
            ],
        )],
        vec![
            style(100, &[(StyleId::Width, StyleValue::Auto)]),
            at(100, 7.0, 8.0),
        ],
        vec![
            style(2, &[(StyleId::Direction, text("rtl"))]),
            at(100, 7.0, 8.0),
        ],
        vec![
            style(2, &[(StyleId::Display, text("flex"))]),
            at(100, 7.0, 8.0),
        ],
        vec![
            style(2, &[(StyleId::Width, StyleValue::Number(150.0))]),
            at(100, 7.0, 8.0),
        ],
        vec![
            Op::CreateView {
                id: 110,
                node_type: NodeType::View,
            },
            Op::SetChildren {
                id: 2,
                children: vec![100, 101, 102, 103, 110],
            },
            at(100, 7.0, 8.0),
        ],
        vec![
            at(100, 7.0, 8.0),
            Op::SetChildren {
                id: 2,
                children: vec![101, 102, 103],
            },
            Op::DestroyView { id: 100 },
        ],
    ];
    for ops in cases {
        let mut canvas = canvas(&hidden);
        canvas.apply(&ops);
        canvas.apply(&[at(101, 11.0, 12.0)]);
        canvas.apply(&[at(101, 13.0, 190.0)]);
    }
}

/// Random moves, each frame a fresh engine's, in canvases that show, clip,
/// hide or scroll their overflow, with a moved box (103) that holds two
/// moved boxes (120, 121) of its own.
#[test]
fn random_moves_lay_out_as_a_fresh_engine() {
    let scroll = [
        (StyleId::OverflowX, text("scroll")),
        (StyleId::OverflowY, text("scroll")),
        (StyleId::PaddingRight, StyleValue::Number(7.0)),
        (StyleId::PaddingBottom, StyleValue::Number(5.0)),
    ];
    let clip = [(StyleId::OverflowX, text("clip"))];
    let hidden = [(StyleId::OverflowY, text("hidden"))];
    for rows in [&[][..], &clip, &hidden, &scroll] {
        let mut canvas = canvas(rows);
        let mut ops = Vec::new();
        for id in [120, 121] {
            ops.push(Op::CreateView {
                id,
                node_type: NodeType::View,
            });
            ops.push(style(
                id,
                &[
                    (StyleId::PositionType, text("absolute")),
                    (StyleId::Left, StyleValue::Number(2.0)),
                    (StyleId::Top, StyleValue::Number(3.0)),
                    (StyleId::Width, StyleValue::Number(4.0)),
                    (StyleId::Height, StyleValue::Number(4.0)),
                ],
            ));
        }
        ops.push(Op::SetChildren {
            id: 103,
            children: vec![120, 121],
        });
        canvas.apply(&ops);
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..40 {
            let mut ops = Vec::new();
            for id in [100, 101, 102, 103, 120, 121] {
                if next() < 0.6 {
                    ops.push(at(id, next() * 260.0 - 30.0, next() * 160.0 - 30.0));
                }
            }
            canvas.apply(&ops);
        }
    }
}

/// What a frame costs the kernel when `n` absolutely positioned boxes in a
/// relative page are each moved every frame by their insets, then laid out.
/// Run with `--release --ignored --nocapture`; `MOVING_N` and
/// `MOVING_FRAMES` pick.
#[test]
#[ignore = "a measurement"]
fn moving_boxes_cost() {
    let n: u32 = std::env::var("MOVING_N").map_or(400, |s| s.parse().unwrap());
    let frames: u32 = std::env::var("MOVING_FRAMES").map_or(300, |s| s.parse().unwrap());
    let offer = Offer::definite(720.0, 1600.0);
    let mut k = Kernel::with_monospace();
    let mut ops = vec![
        Op::CreateView {
            id: 1,
            node_type: NodeType::View,
        },
        style(
            1,
            &[
                (StyleId::Width, StyleValue::Percent(100.0)),
                (StyleId::Height, StyleValue::Percent(100.0)),
                (StyleId::PositionType, text("relative")),
                (StyleId::OverflowX, text("hidden")),
                (StyleId::OverflowY, text("hidden")),
            ],
        ),
    ];
    let at = |i: u32, f: u32| {
        let t = f as f64 * 0.37 + i as f64;
        (
            (t * 7.3) % 680.0 + (i % 13) as f64 * 0.01,
            (t * 3.1) % 1560.0,
        )
    };
    for i in 0..n {
        let d = 10.0 + (i % 30) as f64;
        let (x, y) = at(i, 0);
        ops.push(Op::CreateView {
            id: 10 + i,
            node_type: NodeType::View,
        });
        ops.push(style(
            10 + i,
            &[
                (StyleId::PositionType, text("absolute")),
                (StyleId::Left, StyleValue::Number(x)),
                (StyleId::Top, StyleValue::Number(y)),
                (StyleId::Width, StyleValue::Number(d)),
                (StyleId::Height, StyleValue::Number(d)),
            ],
        ));
    }
    ops.push(Op::SetChildren {
        id: 1,
        children: (10..10 + n).collect(),
    });
    ops.push(Op::AttachRoot { id: 1 });
    k.apply(0, 1, &ops).unwrap();
    k.compute_layout(1, offer).unwrap();
    let (mut commit, mut layout) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    for f in 1..=frames {
        let ops: Vec<Op> = (0..n)
            .map(|i| {
                let (x, y) = at(i, f);
                style(
                    10 + i,
                    &[
                        (StyleId::Left, StyleValue::Number(x)),
                        (StyleId::Top, StyleValue::Number(y)),
                    ],
                )
            })
            .collect();
        let start = std::time::Instant::now();
        k.apply(0, 1 + f as u64, &ops).unwrap();
        let mid = std::time::Instant::now();
        k.compute_layout(1, offer).unwrap();
        commit += mid - start;
        layout += mid.elapsed();
    }
    eprintln!(
        "MOVING n={n}: commit {:?}/frame, layout {:?}/frame",
        commit / frames,
        layout / frames
    );
}

/// What a frame costs the kernel in a wrapping row of `n` fixed 17 by 17
/// cells that clip, each a column of a bar and a label: each bar's width
/// changed (`width`), or a dot made in half the cells and dropped from the
/// others (`dot`), then laid out. Run with `--release --ignored --nocapture`;
/// `CELLS_N`, `CELLS_FRAMES` and `CELLS_PHASE` pick.
#[test]
#[ignore = "a measurement"]
fn cell_changes_cost() {
    let n: u32 = std::env::var("CELLS_N").map_or(400, |s| s.parse().unwrap());
    let frames: u32 = std::env::var("CELLS_FRAMES").map_or(300, |s| s.parse().unwrap());
    let phases = std::env::var("CELLS_PHASE").unwrap_or_else(|_| "width dot".into());
    let offer = Offer::definite(360.0, 800.0);
    let (cell, bar, label, dot) = (1000, 10_000, 20_000, 30_000);
    let view = |id, node_type| Op::CreateView { id, node_type };
    let width = |i: u32, f: u32| {
        (
            StyleId::Width,
            StyleValue::Number(3.0 + ((i + f) % 12) as f64),
        )
    };
    for phase in phases.split(' ') {
        let mut k = Kernel::with_monospace();
        let mut ops = vec![
            view(1, NodeType::View),
            view(2, NodeType::View),
            style(
                2,
                &[
                    (StyleId::Display, text("flex")),
                    (StyleId::FlexDirection, text("row")),
                    (StyleId::FlexWrap, text("wrap")),
                ],
            ),
        ];
        for i in 0..n {
            ops.extend([
                view(cell + i, NodeType::View),
                view(bar + i, NodeType::View),
                view(label + i, NodeType::Text),
                style(
                    cell + i,
                    &[
                        (StyleId::Display, text("flex")),
                        (StyleId::FlexDirection, text("column")),
                        (StyleId::PositionType, text("relative")),
                        (StyleId::Width, StyleValue::Number(17.0)),
                        (StyleId::Height, StyleValue::Number(17.0)),
                        (StyleId::OverflowX, text("hidden")),
                        (StyleId::OverflowY, text("hidden")),
                        (StyleId::AlignItems, text("center")),
                        (StyleId::JustifyContent, text("center")),
                    ],
                ),
                style(
                    bar + i,
                    &[width(i, 0), (StyleId::Height, StyleValue::Number(3.0))],
                ),
                Op::SetProp {
                    id: label + i,
                    prop: crate::PropId::Text,
                    value: (i % 1000).to_string().into(),
                },
                Op::SetChildren {
                    id: cell + i,
                    children: vec![bar + i, label + i],
                },
            ]);
        }
        ops.push(Op::SetChildren {
            id: 2,
            children: (cell..cell + n).collect(),
        });
        ops.push(Op::SetChildren {
            id: 1,
            children: vec![2],
        });
        ops.push(Op::AttachRoot { id: 1 });
        k.apply(0, 1, &ops).unwrap();
        k.compute_layout(1, offer).unwrap();
        let (mut commit, mut layout) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        for f in 1..=frames {
            let mut ops = Vec::new();
            for i in 0..n {
                match phase {
                    "width" => ops.push(style(bar + i, &[width(i, f)])),
                    _ if (i + f) % 2 == 0 => ops.extend([
                        view(dot + i, NodeType::View),
                        style(
                            dot + i,
                            &[
                                (StyleId::PositionType, text("absolute")),
                                (StyleId::Top, StyleValue::Number(1.0)),
                                (StyleId::Right, StyleValue::Number(1.0)),
                                (StyleId::Width, StyleValue::Number(3.0)),
                                (StyleId::Height, StyleValue::Number(3.0)),
                            ],
                        ),
                        Op::SetChildren {
                            id: cell + i,
                            children: vec![bar + i, label + i, dot + i],
                        },
                    ]),
                    _ if f > 1 => ops.extend([
                        Op::SetChildren {
                            id: cell + i,
                            children: vec![bar + i, label + i],
                        },
                        Op::DestroyView { id: dot + i },
                    ]),
                    _ => {}
                }
            }
            let start = std::time::Instant::now();
            k.apply(0, 1 + f as u64, &ops).unwrap();
            let mid = std::time::Instant::now();
            k.compute_layout(1, offer).unwrap();
            commit += mid - start;
            layout += mid.elapsed();
        }
        eprintln!(
            "CELLS n={n} {phase}: commit {:?}/frame, layout {:?}/frame",
            commit / frames,
            layout / frames
        );
    }
}
