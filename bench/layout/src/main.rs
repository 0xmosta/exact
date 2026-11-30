// Taffy as the kernel configures it (the kernel's features, no rounding) on four trees: `grid`, N fixed 34x34 cells in
// a wrapping row (a bar and a one-line label in each, an absolutely positioned dot on some), `feed`, N rows of an
// avatar beside a growing column of a title and a body that wrap and a row of three buttons, `block`, the feed with
// its root and columns `display: block`, and `canvas`, N absolutely positioned boxes in a block. Each op is a frame's
// edit then a layout from the root, except those named `-cell`, `-cell-visible` or `-block`, which lay each changed
// box out alone from the input Taffy kept for it, as the kernel replays a boundary, and those named `-placed` or
// `-resized`, which lay out only what changed in it, its algorithm not run again (`TaffyTree::place_with_measure`,
// `TaffyTree::place_moved`). Prints µs per frame (median, p90), text measure calls per frame, and a digest of the
// layout the op leaves. `MEASURE_NS=<ns>` makes each text measure take that long, standing in for shaping.
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};
use taffy::prelude::*;
use taffy::style_helpers::FromLength;
use taffy::{LayoutInput, LayoutOutput, Overflow, Point};

static MEASURES: AtomicUsize = AtomicUsize::new(0);
static MEASURE_NS: AtomicU64 = AtomicU64::new(0);
const WARM: usize = 10;
const CHAR: f32 = 7.0;
const LINE: f32 = 16.0;

/// A text: its length and its longest word, in characters of `CHAR` px.
#[derive(Clone, Copy)]
struct Text {
    chars: u32,
    word: u32,
}

/// The text measure: a width the box must take (`known`), one to wrap within (`wrap`), or its min-content size.
fn text_size(t: Text, known: Option<f32>, wrap: Option<f32>, min: bool) -> (f32, f32) {
    MEASURES.fetch_add(1, Relaxed);
    let cost = MEASURE_NS.load(Relaxed);
    if cost > 0 {
        let start = Instant::now();
        while start.elapsed() < Duration::from_nanos(cost) {}
    }
    let natural = t.chars as f32 * CHAR;
    let word = t.word as f32 * CHAR;
    let at = if min {
        word
    } else {
        known.or(wrap).map_or(natural, |w| w.max(word))
    };
    let lines = (natural / at).ceil().max(1.0);
    (known.unwrap_or(natural.min(at)), lines * LINE)
}

// As the kernel lays a leaf out: Taffy's leaf algorithm (sizes, padding, bounds), which asks the text for its content.
fn measure(input: LayoutInput, _: NodeId, text: Option<&mut Text>, style: &Style) -> LayoutOutput {
    let text = text.map(|t| *t);
    taffy::compute_leaf_layout(
        input,
        style,
        |_, _| 0.0,
        |known, space| {
            let Some(t) = text else { return Size::ZERO };
            let (wrap, min) = match space.width {
                AvailableSpace::Definite(w) => (Some(w), false),
                AvailableSpace::MinContent => (None, true),
                _ => (None, false),
            };
            let (w, h) = text_size(t, known.width, wrap, min && known.width.is_none());
            Size {
                width: w,
                height: known.height.unwrap_or(h),
            }
        },
    )
}

/// Whether `ONLY` (`<tree>/<op>`, unset for all) names this op.
fn wanted(tree: &str, op: &str) -> bool {
    std::env::var("ONLY").map_or(true, |o| o == format!("{tree}/{op}"))
}

/// Median and p90 µs over `frames` frames, after `WARM` unmeasured, and measure calls per frame.
fn time(frames: usize, mut frame: impl FnMut(usize) -> Duration) -> (f64, f64, f64) {
    (0..WARM).for_each(|f| _ = frame(f));
    MEASURES.store(0, Relaxed);
    let mut us: Vec<f64> = (WARM..WARM + frames)
        .map(|f| frame(f).as_nanos() as f64 / 1000.0)
        .collect();
    us.sort_by(f64::total_cmp);
    (
        us[frames / 2],
        us[frames * 9 / 10],
        MEASURES.load(Relaxed) as f64 / frames as f64,
    )
}

fn timed(f: impl FnOnce()) -> Duration {
    let t = Instant::now();
    f();
    t.elapsed()
}

fn base() -> Style {
    Style {
        display: Display::Flex,
        flex_shrink: 0.0,
        box_sizing: BoxSizing::BorderBox,
        ..Default::default()
    }
}

fn all<T: FromLength>(v: f32) -> Rect<T> {
    Rect {
        left: length(v),
        right: length(v),
        top: length(v),
        bottom: length(v),
    }
}

fn tree() -> TaffyTree<Text> {
    let mut t = TaffyTree::new();
    t.disable_rounding();
    t.set_heights_free(true);
    t
}

fn text_leaf(t: &mut TaffyTree<Text>, text: Text) -> NodeId {
    let style = Style {
        item_measured_by_width: true,
        ..base()
    };
    t.new_leaf_with_context(style, text).unwrap()
}

fn layout(t: &mut TaffyTree<Text>, root: NodeId) {
    let space = Size {
        width: AvailableSpace::MaxContent,
        height: AvailableSpace::MaxContent,
    };
    t.compute_layout_with_measure(root, space, measure).unwrap();
    // The boxes whose layout changed, which the kernel takes after each layout to publish them.
    t.take_layout_changes();
}

/// FNV-1a, which no toolchain update changes, over every box's left, top, width and height rounded to 0.01 px.
fn digest(t: &TaffyTree<Text>, root: NodeId) -> u64 {
    let (mut h, mut stack) = (0xcbf2_9ce4_8422_2325_u64, vec![root]);
    while let Some(n) = stack.pop() {
        let l = t.unrounded_layout(n);
        for v in [l.location.x, l.location.y, l.size.width, l.size.height] {
            for b in ((v * 100.0).round() as i64).to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        stack.extend(t.children(n).unwrap().into_iter().rev());
    }
    h
}

/// An op, its median, p90 and measures per frame, the digest of the layout it leaves, and a note.
type Row = (String, (f64, f64, f64), u64, String);

// ---- grid ----

fn bar_width(i: usize, f: usize) -> f32 {
    (3 + (i + f) % 12) as f32 * 2.0
}

fn label(i: usize, f: usize) -> Text {
    let v = (i + f) % 1000;
    let c = if v < 10 {
        1
    } else if v < 100 {
        2
    } else {
        3
    };
    Text { chars: c, word: c }
}

struct Grid {
    t: TaffyTree<Text>,
    root: NodeId,
    cells: Vec<NodeId>,
    bars: Vec<NodeId>,
    labels: Vec<NodeId>,
    dots: Vec<(NodeId, bool)>,
}

fn bar_style(w: f32) -> Style {
    Style {
        size: Size {
            width: length(w),
            height: length(6.0),
        },
        ..base()
    }
}

impl Grid {
    fn new(n: usize, clip: bool) -> Self {
        let mut t = tree();
        let mut cell_style = Style {
            flex_direction: FlexDirection::Column,
            size: Size {
                width: length(34.0),
                height: length(34.0),
            },
            margin: all(1.0),
            gap: Size {
                width: length(0.0),
                height: length(2.0),
            },
            align_items: AlignItems::CENTER,
            justify_content: JustifyContent::CENTER,
            position: Position::Relative,
            ..base()
        };
        if clip {
            cell_style.overflow = Point {
                x: Overflow::Hidden,
                y: Overflow::Hidden,
            };
        }
        let dot_style = Style {
            position: Position::Absolute,
            inset: Rect {
                left: LengthPercentageAuto::auto(),
                right: length(2.0),
                top: length(2.0),
                bottom: LengthPercentageAuto::auto(),
            },
            size: Size {
                width: length(6.0),
                height: length(6.0),
            },
            ..base()
        };
        let (mut cells, mut bars, mut labels, mut dots) = (vec![], vec![], vec![], vec![]);
        for i in 0..n {
            let bar = t.new_leaf(bar_style(bar_width(i, 0))).unwrap();
            let text = text_leaf(&mut t, label(i, 0));
            let cell = t
                .new_with_children(cell_style.clone(), &[bar, text])
                .unwrap();
            dots.push((t.new_leaf(dot_style.clone()).unwrap(), false));
            cells.push(cell);
            bars.push(bar);
            labels.push(text);
        }
        let row = Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            padding: all(8.0),
            align_items: AlignItems::FLEX_START,
            align_content: AlignContent::FLEX_START,
            ..base()
        };
        let row = t.new_with_children(row, &cells).unwrap();
        let root = Style {
            flex_direction: FlexDirection::Column,
            size: Size {
                width: length(720.0),
                height: Dimension::auto(),
            },
            align_items: AlignItems::STRETCH,
            ..base()
        };
        let root = t.new_with_children(root, &[row]).unwrap();
        Grid {
            t,
            root,
            cells,
            bars,
            labels,
            dots,
        }
    }
}

fn grid(n: usize, frames: usize) -> Vec<Row> {
    let mut rows = vec![];

    // Mount: the tree made and laid out the first time.
    let mount = wanted("grid", "mount").then(|| {
        time((frames / 4).max(1), |_| {
            let mut g = None;
            let d = timed(|| {
                let mut built = Grid::new(n, false);
                layout(&mut built.t, built.root);
                g = Some(built);
            });
            drop(g);
            d
        })
    });

    let mut g = Grid::new(n, false);
    layout(&mut g.t, g.root);
    if let Some(us) = mount {
        rows.push(("mount".into(), us, digest(&g.t, g.root), String::new()));
    }
    let mut op = |name: &str, edit: &mut dyn FnMut(&mut Grid, usize)| {
        if !wanted("grid", name) {
            return;
        }
        let us = time(frames, |f| {
            timed(|| {
                edit(&mut g, f);
                layout(&mut g.t, g.root)
            })
        });
        rows.push((name.into(), us, digest(&g.t, g.root), String::new()));
    };
    op("noop", &mut |_, _| {});
    op("width", &mut |g, f| {
        (0..n).for_each(|i| {
            g.t.set_style(g.bars[i], bar_style(bar_width(i, f)))
                .unwrap()
        })
    });
    // Each visit to a bar changes its width.
    let one = |f: usize| 4.0 + (f / n % 2) as f32;
    op("width-one", &mut |g, f| {
        g.t.set_style(g.bars[f % n], bar_style(one(f))).unwrap()
    });
    op("text", &mut |g, f| {
        (0..n).for_each(|i| {
            *g.t.get_node_context_mut(g.labels[i]).unwrap() = label(i, f);
            g.t.mark_dirty(g.labels[i]).unwrap();
        })
    });
    op("dot", &mut |g, f| {
        for i in 0..n {
            let want = (i + f) % 2 == 0;
            let (dot, shown) = &mut g.dots[i];
            if want != *shown {
                if want {
                    g.t.add_child(g.cells[i], *dot).unwrap();
                } else {
                    g.t.remove_child(g.cells[i], *dot).unwrap();
                }
                *shown = want;
            }
        }
    });

    // Each changed cell laid out alone from the input Taffy kept for it, as the kernel replays a boundary, or from the
    // root where it kept none. The kernel replays only a box that clips both axes (`boundary_style` in
    // kernel/src/layout.rs). `width-cell-visible`'s cells do not clip, so Taffy keeps an input for one only while its
    // row has not probed it for its automatic minimum size.
    for (name, clip) in [("width-cell", true), ("width-cell-visible", false)] {
        if !wanted("grid", name) {
            continue;
        }
        let mut g = Grid::new(n, clip);
        g.cells
            .iter()
            .for_each(|&cell| g.t.track_layout_input(cell, true));
        layout(&mut g.t, g.root);
        let (mut boundary, mut from_root) = (0, 0);
        let us = time(frames, |f| {
            timed(|| {
                let mut root = false;
                for i in 0..n {
                    let (cell, bar) = (g.cells[i], g.bars[i]);
                    g.t.set_style_unmarked(bar, bar_style(bar_width(i, f)));
                    if let Some((input, _)) = g.t.last_layout_input(cell) {
                        g.t.mark_dirty_to(bar, cell);
                        g.t.compute_boundary_with_measure(cell, input, measure);
                        boundary += (f >= WARM) as usize;
                    } else {
                        g.t.mark_dirty(bar).unwrap();
                        from_root += (f >= WARM) as usize;
                        root = true;
                    }
                }
                if root {
                    layout(&mut g.t, g.root);
                }
            })
        });
        let note = format!(
            "per frame: {} cells at a boundary, {} from the root",
            boundary / frames,
            from_root / frames
        );
        rows.push((name.into(), us, digest(&g.t, g.root), note));
    }

    // As `width-cell`, but each bar is laid out alone at its new width, its cell's flow kept.
    if wanted("grid", "width-resized") {
        let mut g = Grid::new(n, true);
        g.cells
            .iter()
            .for_each(|&cell| g.t.track_layout_input(cell, true));
        layout(&mut g.t, g.root);
        let mut whole = 0;
        let us = time(frames, |f| {
            timed(|| {
                for i in 0..n {
                    let (cell, bar) = (g.cells[i], g.bars[i]);
                    g.t.set_style_unmarked(bar, bar_style(bar_width(i, f)));
                    g.t.mark_dirty_to(bar, bar);
                    let (input, previous) = g.t.last_layout_input(cell).unwrap();
                    if g.t
                        .place_with_measure(cell, input, previous, |c| c == bar, measure)
                        .is_none()
                    {
                        g.t.mark_dirty_to(cell, cell);
                        g.t.compute_boundary_with_measure(cell, input, measure);
                        whole += (f >= WARM) as usize;
                    }
                }
            })
        });
        let note = format!("per frame: {} cells laid out whole", whole / frames);
        rows.push(("width-resized".into(), us, digest(&g.t, g.root), note));
    }

    // `dot`, each changed cell laid out alone from the final layout Taffy saved for it, as the kernel replays a
    // containing block (kernel/src/layout/absolute.rs), or, with `-placed`, only its absolute pass run.
    for name in ["dot-cell", "dot-placed"] {
        if !wanted("grid", name) {
            continue;
        }
        let mut g = Grid::new(n, false);
        g.cells
            .iter()
            .for_each(|&cell| g.t.track_layout_input(cell, true));
        layout(&mut g.t, g.root);
        let us = time(frames, |f| {
            timed(|| {
                for i in 0..n {
                    let want = (i + f) % 2 == 0;
                    let (cell, (dot, shown)) = (g.cells[i], &mut g.dots[i]);
                    if want == *shown {
                        continue;
                    }
                    let children: &[NodeId] = if want {
                        &[g.bars[i], g.labels[i], *dot]
                    } else {
                        &[g.bars[i], g.labels[i]]
                    };
                    g.t.set_children_unmarked(cell, children);
                    *shown = want;
                    let (input, previous) = g.t.saved_layout(cell).unwrap();
                    let placed = (name == "dot-placed")
                        .then(|| {
                            g.t.place_with_measure(cell, input, previous, |_| false, measure)
                        })
                        .flatten();
                    let output = placed.unwrap_or_else(|| {
                        g.t.mark_dirty_to(cell, cell);
                        g.t.compute_boundary_with_measure(cell, input, measure)
                    });
                    // The dot lies inside the cell: its row reads nothing that changed.
                    assert_eq!(output.size, previous.size);
                }
            })
        });
        rows.push((name.into(), us, digest(&g.t, g.root), String::new()));
    }
    rows
}

// ---- canvas ----

struct Canvas {
    t: TaffyTree<Text>,
    root: NodeId,
    canvas: NodeId,
    boxes: Vec<NodeId>,
}

/// Box `i`'s style in frame `f`: a 10 to 39 px square at a left and top inset that move every frame.
fn box_style(i: usize, f: usize) -> Style {
    let t = f as f32 * 0.37 + i as f32;
    let d = 10.0 + (i % 30) as f32;
    Style {
        position: Position::Absolute,
        inset: Rect {
            left: length((t * 7.3) % 680.0),
            right: LengthPercentageAuto::auto(),
            top: length((t * 3.1) % 1560.0),
            bottom: LengthPercentageAuto::auto(),
        },
        size: Size {
            width: length(d),
            height: length(d),
        },
        ..base()
    }
}

impl Canvas {
    fn new(n: usize) -> Self {
        let mut t = tree();
        let boxes: Vec<_> = (0..n)
            .map(|i| t.new_leaf(box_style(i, 0)).unwrap())
            .collect();
        let canvas = Style {
            display: Display::Block,
            position: Position::Relative,
            overflow: Point {
                x: Overflow::Hidden,
                y: Overflow::Hidden,
            },
            size: Size {
                width: length(720.0),
                height: length(1600.0),
            },
            ..base()
        };
        let canvas = t.new_with_children(canvas, &boxes).unwrap();
        t.track_layout_input(canvas, true);
        let root = t
            .new_with_children(feed_root(720.0, Display::Flex), &[canvas])
            .unwrap();
        Canvas {
            t,
            root,
            canvas,
            boxes,
        }
    }
}

fn canvas(n: usize, frames: usize) -> Vec<Row> {
    let mut rows = vec![];
    // Every box moved by its insets each frame, then laid out from the root (`move`), the canvas replayed as the
    // kernel replays a box that clips (`move-block`), or the boxes placed without the canvas's layout (`move-placed`).
    for name in ["move", "move-block", "move-placed"] {
        if !wanted("canvas", name) {
            continue;
        }
        let mut g = Canvas::new(n);
        layout(&mut g.t, g.root);
        let us = time(frames, |f| {
            timed(|| {
                for i in 0..n {
                    g.t.set_style_unmarked(g.boxes[i], box_style(i, f));
                }
                let (input, _) = g.t.last_layout_input(g.canvas).unwrap();
                match name {
                    "move" => {
                        g.boxes.iter().for_each(|&b| g.t.mark_dirty(b).unwrap());
                        layout(&mut g.t, g.root);
                    }
                    "move-block" => {
                        g.boxes.iter().for_each(|&b| g.t.mark_dirty_to(b, g.canvas));
                        g.t.compute_boundary_with_measure(g.canvas, input, measure);
                    }
                    _ => assert!(g.t.place_moved(g.canvas, g.boxes.iter().copied())),
                }
            })
        });
        rows.push((name.into(), us, digest(&g.t, g.root), String::new()));
    }
    rows
}

// ---- feed ----

fn title(i: usize, f: usize) -> Text {
    Text {
        chars: 20 + ((i + f) % 20) as u32,
        word: 8,
    }
}

fn body(i: usize, f: usize) -> Text {
    Text {
        chars: 60 + ((i * 37 + f * 11) % 180) as u32,
        word: 9,
    }
}

fn button(i: usize, k: usize) -> Text {
    let c = 4 + ((i + k) % 5) as u32;
    Text { chars: c, word: c }
}

// A new width each frame, as a drag makes, so no frame finds its answer in a cache.
fn feed_width(f: usize) -> f32 {
    720.0 - (f % 97) as f32
}

struct Feed {
    t: TaffyTree<Text>,
    root: NodeId,
    bodies: Vec<NodeId>,
}

fn feed_root(w: f32, display: Display) -> Style {
    Style {
        display,
        flex_direction: FlexDirection::Column,
        size: Size {
            width: length(w),
            height: Dimension::auto(),
        },
        align_items: AlignItems::STRETCH,
        ..base()
    }
}

impl Feed {
    fn new(n: usize, display: Display) -> Self {
        let mut t = tree();
        let row = Style {
            flex_direction: FlexDirection::Row,
            padding: all(12.0),
            gap: Size {
                width: length(12.0),
                height: length(0.0),
            },
            align_items: AlignItems::FLEX_START,
            ..base()
        };
        let avatar = Style {
            size: Size {
                width: length(80.0),
                height: length(80.0),
            },
            ..base()
        };
        let content = Style {
            display,
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            flex_shrink: 1.0,
            flex_basis: length(0.0),
            gap: Size {
                width: length(0.0),
                height: length(4.0),
            },
            align_items: AlignItems::STRETCH,
            ..base()
        };
        let actions = Style {
            flex_direction: FlexDirection::Row,
            gap: Size {
                width: length(8.0),
                height: length(0.0),
            },
            align_items: AlignItems::FLEX_START,
            ..base()
        };
        let button = Style {
            flex_direction: FlexDirection::Row,
            padding: Rect {
                left: length(8.0),
                right: length(8.0),
                top: length(4.0),
                bottom: length(4.0),
            },
            ..base()
        };
        let (mut rows, mut bodies) = (vec![], vec![]);
        for i in 0..n {
            let buttons: Vec<_> = (0..3)
                .map(|k| {
                    let label = text_leaf(&mut t, self::button(i, k));
                    t.new_with_children(button.clone(), &[label]).unwrap()
                })
                .collect();
            let acts = t.new_with_children(actions.clone(), &buttons).unwrap();
            let head = text_leaf(&mut t, title(i, 0));
            let text = text_leaf(&mut t, body(i, 0));
            let col = t
                .new_with_children(content.clone(), &[head, text, acts])
                .unwrap();
            let pic = t.new_leaf(avatar.clone()).unwrap();
            rows.push(t.new_with_children(row.clone(), &[pic, col]).unwrap());
            bodies.push(text);
        }
        let root = t
            .new_with_children(feed_root(feed_width(0), display), &rows)
            .unwrap();
        Feed { t, root, bodies }
    }
}

fn feed(tree: &str, display: Display, n: usize, frames: usize) -> Vec<Row> {
    let mut rows = vec![];
    let mount = wanted(tree, "mount").then(|| {
        time((frames / 4).max(1), |_| {
            let mut g = None;
            let d = timed(|| {
                let mut built = Feed::new(n, display);
                layout(&mut built.t, built.root);
                g = Some(built);
            });
            drop(g);
            d
        })
    });

    let mut g = Feed::new(n, display);
    layout(&mut g.t, g.root);
    if let Some(us) = mount {
        rows.push(("mount".into(), us, digest(&g.t, g.root), String::new()));
    }
    let mut op = |name: &str, edit: &mut dyn FnMut(&mut Feed, usize)| {
        if !wanted(tree, name) {
            return;
        }
        let us = time(frames, |f| {
            timed(|| {
                edit(&mut g, f);
                layout(&mut g.t, g.root)
            })
        });
        rows.push((name.into(), us, digest(&g.t, g.root), String::new()));
    };
    op("noop", &mut |_, _| {});
    op("text", &mut |g, f| {
        (0..n).for_each(|i| {
            *g.t.get_node_context_mut(g.bodies[i]).unwrap() = body(i, f);
            g.t.mark_dirty(g.bodies[i]).unwrap();
        })
    });
    op("text-one", &mut |g, f| {
        *g.t.get_node_context_mut(g.bodies[f % n]).unwrap() = body(f % n, f);
        g.t.mark_dirty(g.bodies[f % n]).unwrap();
    });
    op("width", &mut |g, f| {
        g.t.set_style(g.root, feed_root(feed_width(f), display))
            .unwrap()
    });
    rows
}

fn main() {
    let frames: usize = std::env::args().nth(1).map_or(200, |s| s.parse().unwrap());
    let cost = std::env::var("MEASURE_NS").map_or(0, |s| s.parse().unwrap());
    MEASURE_NS.store(cost, Relaxed);
    println!(
        "{:6} {:>5} {:18} | {:>9} {:>9} | {:>8} | layout",
        "tree", "n", "op", "median µs", "p90 µs", "measures"
    );
    let report = |tree: &str, n: usize, rows: Vec<Row>| {
        for (op, (median, p90, measures), digest, note) in rows {
            let line = format!(
                "{tree:6} {n:5} {op:18} | {median:9.1} {p90:9.1} | {measures:8.0} | {digest:016x} {note}"
            );
            println!("{}", line.trim_end());
        }
    };
    for n in [400, 1600] {
        report("grid", n, grid(n, frames));
    }
    for n in [100, 400] {
        report("feed", n, feed("feed", Display::Flex, n, frames));
    }
    report("block", 400, feed("block", Display::Block, 400, frames));
    for n in [400, 1600] {
        report("canvas", n, canvas(n, frames));
    }
}
