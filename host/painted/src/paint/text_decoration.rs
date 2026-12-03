//! CSS Text Decoration 3/4 paint-only text decorations (LLP 1001):
//! `underline` and `line-through` with `solid`, `double`, `dotted`, `dashed`,
//! `wavy` styles, explicit colours, `auto`/`from-font`/length/percentage
//! thicknesses, and inherited `text-underline-offset`.
use super::border::{BorderFill, PathOp};
use super::text_shadow::Shadow;
use super::{Backend, Painter, Rect4, Shape};
use crate::text::decorations::FieldDecorationStyle;
use crate::text::markup::{STRIKE, UNDERLINE};
use crate::text::{Paragraph, RunPaint};
use exact_kernel::style::TextDecorationThickness;
use exact_kernel::{
    Dimension, Kernel, NodeType, PropId, StyleId, TextDecorationLine, TextDecorationStyle, ViewId,
};
use std::collections::HashMap;
use std::f32::consts::PI;
use tiny_skia::Transform;

/// Circle-to-cubic control distance for a quarter arc (matching `paint/border.rs`).
const K: f32 = 0.552_284_8;

struct Decoration {
    run: usize,
    first_run: usize,
    last_run: usize,
    line: TextDecorationLine,
    foreground: bool,
    x0: f32,
    x1: f32,
    center_y: f32,
    thickness: f32,
    style: TextDecorationStyle,
    paint: DecorationPaint,
}

#[derive(Clone, Copy, PartialEq)]
struct DecorationPaint {
    source: ViewId,
    depth: usize,
    color: [u8; 4],
    shadow: Option<Shadow>,
}

fn vertical_extent(
    center_y: f32,
    thickness: f32,
    style: TextDecorationStyle,
    line: TextDecorationLine,
) -> (f32, f32) {
    let half = thickness * 0.5;
    match style {
        TextDecorationStyle::Solid | TextDecorationStyle::Dotted | TextDecorationStyle::Dashed => {
            (center_y - half, center_y + half)
        }
        TextDecorationStyle::Double => {
            let step = thickness + thickness.max(1.0);
            if line == TextDecorationLine::Underline {
                (center_y - half, center_y + step + half)
            } else {
                let shift = step * 0.5;
                (center_y - shift - half, center_y + shift + half)
            }
        }
        TextDecorationStyle::Wavy => {
            let amp = (thickness * 1.25).max(1.0);
            (center_y - amp - half, center_y + amp + half)
        }
    }
}

fn push_circle(ops: &mut Vec<PathOp>, cx: f32, cy: f32, r: f32) {
    let kr = K * r;
    ops.push(PathOp::Move(cx + r, cy));
    ops.push(PathOp::Cubic(cx + r, cy + kr, cx + kr, cy + r, cx, cy + r));
    ops.push(PathOp::Cubic(cx - kr, cy + r, cx - r, cy + kr, cx - r, cy));
    ops.push(PathOp::Cubic(cx - r, cy - kr, cx - kr, cy - r, cx, cy - r));
    ops.push(PathOp::Cubic(cx + kr, cy - r, cx + r, cy - kr, cx + r, cy));
    ops.push(PathOp::Close);
}

fn wavy_ops(ox: f32, oy: f32, x0: f32, x1: f32, cy: f32, t: f32) -> Vec<PathOp> {
    let width = x1 - x0;
    if width <= 0.0 || t <= 0.0 {
        return Vec::new();
    }
    let amp = (t * 1.25).max(1.0);
    let half = (2.5 * amp).max(2.5);
    let half_t = t * 0.5;
    let step = (half / 8.0).max(0.5);
    let count = ((width / step).ceil() as usize).max(2);
    let mut top = Vec::with_capacity(count + 1);
    let mut bot = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let x = if i == count {
            x1
        } else {
            (x0 + i as f32 * (width / count as f32)).min(x1)
        };
        let phase = PI * (x - x0) / half;
        let y = cy - amp * phase.cos();
        let dydx = (amp * PI / half) * phase.sin();
        let inv = 1.0 / (1.0 + dydx * dydx).sqrt();
        let nx = -dydx * inv;
        let ny = inv;
        let tx = (x - nx * half_t).clamp(x0, x1);
        let bx = (x + nx * half_t).clamp(x0, x1);
        top.push((ox + tx, oy + y - ny * half_t));
        bot.push((ox + bx, oy + y + ny * half_t));
    }
    let mut ops = Vec::with_capacity(top.len() + bot.len() + 2);
    ops.push(PathOp::Move(top[0].0, top[0].1));
    for &(x, y) in &top[1..] {
        ops.push(PathOp::Line(x, y));
    }
    for &(x, y) in bot.iter().rev() {
        ops.push(PathOp::Line(x, y));
    }
    ops.push(PathOp::Close);
    ops
}

impl Decoration {
    fn bounds(&self) -> Rect4 {
        let (top, bottom) = vertical_extent(self.center_y, self.thickness, self.style, self.line);
        (
            self.x0,
            top,
            (self.x1 - self.x0).max(0.0),
            (bottom - top).max(0.0),
        )
    }

    fn emit(&self, backend: &mut dyn Backend, origin: (f32, f32), color: [u8; 4], ts: Transform) {
        let (ox, oy) = origin;
        let width = self.x1 - self.x0;
        let t = self.thickness;
        if width <= 0.0 || t <= 0.0 || color[3] == 0 {
            return;
        }
        let half = t * 0.5;
        let cy = self.center_y;
        match self.style {
            TextDecorationStyle::Solid => {
                backend.fill(
                    &Shape::rect((ox + self.x0, oy + cy - half, width, t)),
                    color,
                    ts,
                );
            }
            TextDecorationStyle::Double => {
                let step = t + t.max(1.0);
                if self.line == TextDecorationLine::Underline {
                    backend.fill(
                        &Shape::rect((ox + self.x0, oy + cy - half, width, t)),
                        color,
                        ts,
                    );
                    backend.fill(
                        &Shape::rect((ox + self.x0, oy + cy + step - half, width, t)),
                        color,
                        ts,
                    );
                } else {
                    let shift = step * 0.5;
                    backend.fill(
                        &Shape::rect((ox + self.x0, oy + cy - shift - half, width, t)),
                        color,
                        ts,
                    );
                    backend.fill(
                        &Shape::rect((ox + self.x0, oy + cy + shift - half, width, t)),
                        color,
                        ts,
                    );
                }
            }
            TextDecorationStyle::Dashed => {
                let dash = (3.0 * t).max(2.0);
                let gap = (2.0 * t).max(1.0);
                let pitch = dash + gap;
                let mut x = self.x0;
                while x < self.x1 {
                    let w = dash.min(self.x1 - x);
                    if w > 0.0 {
                        backend.fill(&Shape::rect((ox + x, oy + cy - half, w, t)), color, ts);
                    }
                    x += pitch;
                }
            }
            TextDecorationStyle::Dotted => {
                let mut ops = Vec::new();
                if width <= t {
                    let r = (width * 0.5).min(half);
                    if r > 0.0 {
                        push_circle(&mut ops, ox + (self.x0 + self.x1) * 0.5, oy + cy, r);
                    }
                } else {
                    let pitch = (2.0 * t).max(2.0);
                    let mut cx = self.x0 + half;
                    while cx - half < self.x1 {
                        if cx + half <= self.x1 + 0.5 {
                            push_circle(&mut ops, ox + cx, oy + cy, half);
                        }
                        cx += pitch;
                    }
                }
                if !ops.is_empty() {
                    let part = BorderFill {
                        region: ops,
                        clip: None,
                        ring_clip: None,
                        color,
                        ring: None,
                    };
                    backend.fill_border(&part, ts);
                }
            }
            TextDecorationStyle::Wavy => {
                let ops = wavy_ops(ox, oy, self.x0, self.x1, cy, t);
                if !ops.is_empty() {
                    let part = BorderFill {
                        region: ops,
                        clip: None,
                        ring_clip: None,
                        color,
                        ring: None,
                    };
                    backend.fill_border(&part, ts);
                }
            }
        }
    }
}

pub(super) struct Decorations(Vec<Decoration>);

impl Decorations {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a box with a painted line ends just before `run`.
    pub(super) fn ends_at(&self, run: usize) -> bool {
        self.0.iter().any(|d| d.foreground && d.last_run + 1 == run)
    }

    /// Union bounding box of all foreground decorations in paragraph coordinates.
    pub(super) fn foreground_bounds(&self) -> Option<Rect4> {
        let mut rect: Option<Rect4> = None;
        for d in self.0.iter().filter(|d| d.foreground) {
            let b = d.bounds();
            if b.2 <= 0.0 || b.3 <= 0.0 {
                continue;
            }
            rect = Some(match rect {
                Some((x, y, w, h)) => {
                    let x0 = x.min(b.0);
                    let y0 = y.min(b.1);
                    (
                        x0,
                        y0,
                        (x + w).max(b.0 + b.2) - x0,
                        (y + h).max(b.1 + b.3) - y0,
                    )
                }
                None => b,
            });
        }
        rect
    }

    /// Underlines precede their run; strikes follow their declaring box's last run.
    pub(super) fn paint(
        &self,
        backend: &mut dyn Backend,
        range: std::ops::Range<usize>,
        origin: (f32, f32),
        ts: Transform,
        line: TextDecorationLine,
    ) {
        for d in self.0.iter().filter(|d| {
            let run = if line == TextDecorationLine::LineThrough {
                d.last_run
            } else {
                d.run
            };
            d.foreground && d.line == line && range.contains(&run)
        }) {
            d.emit(backend, origin, d.paint.color, ts);
        }
    }

    /// Each declaring box's whole decoration in one mask, so a blur has no
    /// seam where a descendant overrides the shadow. Ordered by the box's first
    /// run, ancestors before descendants. A Markdown span is a box of its own,
    /// beside the other spans of its text.
    pub(super) fn shadows(&self) -> Vec<DecorationShadow<'_>> {
        let mut shadows: Vec<DecorationShadow<'_>> = Vec::new();
        for d in &self.0 {
            let Some(shadow) = d.paint.shadow else {
                continue;
            };
            match shadows.iter_mut().find(|s| {
                s.mask.0[0].paint.source == d.paint.source
                    && s.first_run == d.first_run
                    && s.shadow == shadow
            }) {
                Some(s) => s.mask.0.push(d),
                None => shadows.push(DecorationShadow {
                    first_run: d.first_run,
                    shadow,
                    mask: DecorationMask(vec![d]),
                }),
            }
        }
        shadows.sort_by_key(|s| (s.first_run, s.mask.0[0].paint.depth));
        shadows
    }
}

pub(super) struct DecorationShadow<'a> {
    pub first_run: usize,
    pub shadow: Shadow,
    pub mask: DecorationMask<'a>,
}

#[derive(Default)]
pub(super) struct DecorationMask<'a>(Vec<&'a Decoration>);

impl DecorationMask<'_> {
    pub(super) fn paint(&self, backend: &mut dyn Backend, origin: (f32, f32), ts: Transform) {
        for d in &self.0 {
            d.emit(backend, origin, [0, 0, 0, 255], ts);
        }
    }

    pub(super) fn bounds(&self, rect: Rect4) -> Rect4 {
        self.0.iter().fold(rect, |(x, y, w, h), d| {
            let (left, top, width, height) = d.bounds();
            let (x0, y0) = (x.min(left), y.min(top));
            (
                x0,
                y0,
                (x + w).max(left + width) - x0,
                (y + h).max(top + height) - y0,
            )
        })
    }
}

#[derive(Clone, Copy)]
struct DeclaredBox {
    line: TextDecorationLine,
    style: TextDecorationStyle,
    thickness: TextDecorationThickness,
    font_size: f32,
    paint: DecorationPaint,
}

fn resolve_thickness(
    thickness: TextDecorationThickness,
    box_font_size: f32,
    font_stroke: f32,
) -> Option<f32> {
    let fallback = (box_font_size / 16.0).max(0.5);
    let w = match thickness {
        TextDecorationThickness::Auto => {
            if font_stroke > 0.0 {
                font_stroke
            } else {
                fallback.max(1.0)
            }
        }
        TextDecorationThickness::FromFont => {
            if font_stroke > 0.0 {
                font_stroke
            } else {
                fallback
            }
        }
        TextDecorationThickness::Length(px) => px,
        TextDecorationThickness::Percent(p) => box_font_size * p / 100.0,
    };
    (w.is_finite() && w > 0.0).then_some(w)
}

fn resolve_underline_offset(kernel: &Kernel, id: ViewId, font_size: f32) -> Option<f32> {
    let node = kernel.node(id)?;
    let d = node.computed_row(StyleId::TextUnderlineOffset, |s| {
        s.text_underline_offset.clone()
    });
    if matches!(d, Dimension::Auto) {
        return None;
    }
    let env = kernel.env_of(id);
    let px = d.at_basis(&env, font_size);
    px.is_finite().then_some(px)
}

fn push_merged(lines: &mut Vec<Decoration>, next: Decoration) {
    if next.x1 <= next.x0 || next.thickness <= 0.0 {
        return;
    }
    if let Some(prev) = lines.iter_mut().rev().take(8).find(|p| {
        p.line == next.line
            && p.foreground == next.foreground
            && p.style == next.style
            && p.paint == next.paint
            && p.first_run == next.first_run
            && p.last_run == next.last_run
            && (p.center_y - next.center_y).abs() <= 0.25
            && (p.thickness - next.thickness).abs() <= 0.25
            && next.x0 <= p.x1 + 0.5
            && next.x1 >= p.x0 - 0.5
    }) {
        prev.x0 = prev.x0.min(next.x0);
        prev.x1 = prev.x1.max(next.x1);
        prev.run = prev.run.min(next.run);
        return;
    }
    lines.push(next);
}

impl Painter {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn text_decorations(
        &mut self,
        kernel: &Kernel,
        paragraph: &Paragraph,
        palette: &[RunPaint],
        reveal: Option<ViewId>,
        selected: std::ops::Range<usize>,
        run_shadows: Option<&[Option<Shadow>]>,
        field_decorations: Option<&[FieldDecorationStyle]>,
    ) -> Decorations {
        // CSS Text Decoration 3 §2.1: a box's lines are drawn through its
        // in-flow descendants' visible text in the box's colour, style and
        // thickness, whatever the box's own visibility. Out-of-flow boxes and
        // atomic controls stop propagation from ancestors above them. Keep
        // covered lines for their shadows; only the nearest box's foreground
        // line shows.
        let runs = paragraph.runs();
        let has_marked_run = runs.iter().any(|run| run.mark & (UNDERLINE | STRIKE) != 0);
        let mut run_ranges = HashMap::new();
        let mut flags: Vec<Option<Vec<DeclaredBox>>> = Vec::new();
        let mut underline_offsets: Vec<Option<f32>> = Vec::new();
        let mut end = selected.start;
        // Adjacent runs of a field or Markdown paragraph share one source box.
        for group in palette[selected].chunk_by(|a, b| a.source == b.source) {
            let start = end;
            end += group.len();
            let source = group[0].source;
            if !super::paints(kernel, source, reveal) {
                continue;
            }
            let mut boxes = Vec::new();
            let mut current = kernel.node(source);
            let mut in_paragraph = true;
            while let Some(node) = current {
                if node.style.text_decoration_line != TextDecorationLine::None {
                    let explicit_color = node
                        .style
                        .rare
                        .text_decoration_color
                        .map(|c| super::rgba(c.resolve(self.dark)));
                    // A leaf's own `currentcolor` follows the presented run colour;
                    // Markdown and ancestor boxes supply their own colour.
                    let color = explicit_color.or_else(|| {
                        (node.id != source || node.props.str(PropId::Markup) == Some("markdown"))
                            .then(|| super::rgba(node.text_color().resolve(self.dark)))
                    });
                    run_ranges.entry(node.id).or_insert((start, end - 1)).1 = end - 1;
                    boxes.push((
                        node,
                        color,
                        node.style.rare.text_decoration_style,
                        node.style.rare.text_decoration_thickness,
                        node.computed_row(StyleId::FontSize, |s| s.font_size),
                    ));
                }
                let parent = node.parent.and_then(|parent| kernel.node(parent));
                // Once leaving the inline Text subtree into block containers,
                // stop ascending past an out-of-flow or atomic box.
                let leaving_paragraph = in_paragraph
                    && parent
                        .as_ref()
                        .is_none_or(|p| p.node_type != NodeType::Text);
                let out_of_flow = node.layout_position().is_out_of_flow();
                let atomic = !in_paragraph
                    && matches!(node.node_type, NodeType::Pressable | NodeType::Control);
                if (leaving_paragraph || !in_paragraph) && (out_of_flow || atomic) {
                    break;
                }
                if leaving_paragraph {
                    in_paragraph = false;
                }
                current = parent;
            }
            if boxes.is_empty() && !has_marked_run {
                continue;
            }
            if flags.is_empty() {
                flags.resize_with(palette.len(), || None);
                underline_offsets.resize(palette.len(), None);
            }
            let leaf_size = kernel
                .node(source)
                .map_or(16.0, |n| n.computed_row(StyleId::FontSize, |s| s.font_size));
            let uo = resolve_underline_offset(kernel, source, leaf_size);
            for ((flag, uo_slot), run) in flags[start..end]
                .iter_mut()
                .zip(underline_offsets[start..end].iter_mut())
                .zip(group)
            {
                *uo_slot = uo;
                let declarations = boxes
                    .iter()
                    .enumerate()
                    .map(|(i, (node, color, style, thickness, font_size))| {
                        let color = color.unwrap_or(run.color);
                        DeclaredBox {
                            line: node.style.text_decoration_line,
                            style: *style,
                            thickness: *thickness,
                            font_size: *font_size,
                            paint: DecorationPaint {
                                source: node.id,
                                depth: boxes.len() - i - 1,
                                color,
                                shadow: run_shadows
                                    .is_none()
                                    .then(|| self.text_shadow(node, color))
                                    .flatten(),
                            },
                        }
                    })
                    .collect::<Vec<_>>();
                *flag = Some(declarations);
            }
        }
        if run_ranges.is_empty() && !has_marked_run {
            return Decorations(Vec::new());
        }
        if flags.is_empty() {
            flags.resize_with(palette.len(), || None);
            underline_offsets.resize(palette.len(), None);
        }
        let underlines = flags
            .iter()
            .flatten()
            .flatten()
            .any(|d| d.line.has_underline())
            || runs.iter().any(|r| r.mark & UNDERLINE != 0);
        if underlines && !self.decoration_warning {
            self.decoration_warning = true;
            self.notes.push(
                "CSS text-decoration: underline text-decoration-skip-ink:auto is not implemented on the painted host (LLP 1001)".into(),
            );
        }
        // A Markdown or field decoration piece's lines span adjacent runs sharing
        // the same marks, href, shadow and field decoration style.
        let lines_of = |i: usize| {
            let fd = field_decorations.and_then(|d| d.get(i).copied());
            (
                runs[i].mark & (UNDERLINE | STRIKE),
                runs[i].href.as_str(),
                run_shadows.map(|shadows| shadows[i]),
                fd.map(|d| d.style),
                fd.map(|d| d.color),
                fd.map(|d| d.thickness.css()),
            )
        };
        let mut spans: Vec<(usize, usize)> = (0..runs.len()).map(|i| (i, i)).collect();
        for i in 1..runs.len() {
            if lines_of(i) == lines_of(i - 1) {
                spans[i].0 = spans[i - 1].0;
            }
        }
        for i in (1..runs.len()).rev() {
            if lines_of(i - 1) == lines_of(i) {
                spans[i - 1].1 = spans[i].1;
            }
        }
        let run_metrics: Vec<(f32, f32, f32)> = (0..runs.len())
            .map(|i| paragraph.decoration_metrics(i))
            .collect();
        let mut lines = Vec::new();
        for (glyph, baseline, run) in paragraph.glyphs_with_runs() {
            let paint = palette[run];
            let Some(declarations) = &flags[run] else {
                continue;
            };
            let (font_underline_below, font_stroke, font_strike_above) =
                run_metrics.get(run).copied().unwrap_or((0.0, 0.0, 0.0));
            // A Markdown piece's or textarea decoration's own lines.
            let mark = runs.get(run).map_or(0, |r| r.mark);
            let marked_line = match (mark & UNDERLINE != 0, mark & STRIKE != 0) {
                (true, true) => TextDecorationLine::UnderlineLineThrough,
                (true, false) => TextDecorationLine::Underline,
                (false, true) => TextDecorationLine::LineThrough,
                (false, false) => TextDecorationLine::None,
            };
            let marked = (marked_line != TextDecorationLine::None).then(|| {
                let fd = field_decorations
                    .and_then(|d| d.get(run).copied())
                    .unwrap_or_default();
                let color = fd
                    .color
                    .map_or(paint.color, |c| super::rgba(c.resolve(self.dark)));
                (
                    DeclaredBox {
                        line: marked_line,
                        style: fd.style,
                        thickness: fd.thickness,
                        font_size: glyph.font_size,
                        paint: DecorationPaint {
                            source: paint.source,
                            depth: declarations.len(),
                            color,
                            shadow: run_shadows.map_or_else(
                                || {
                                    kernel
                                        .node(paint.source)
                                        .and_then(|node| self.text_shadow(&node, color))
                                },
                                |shadows| shadows[run],
                            ),
                        },
                    },
                    spans[run],
                )
            });
            let (x0, x1) = (
                glyph.x.min(glyph.x + glyph.w),
                glyph.x.max(glyph.x + glyph.w),
            );
            let uo = underline_offsets[run];
            let (mut underlined, mut struck) = (false, false);
            // Markdown / field marks are nearest, followed by boxes from child to ancestor.
            for (decl, (first_run, last_run)) in marked.into_iter().chain(
                declarations
                    .iter()
                    .map(|d| (*d, run_ranges[&d.paint.source])),
            ) {
                let Some(thickness) =
                    resolve_thickness(decl.thickness, decl.font_size, font_stroke)
                else {
                    continue;
                };
                if decl.line.has_underline() {
                    let center_y = match uo {
                        // CSS Text Decoration 4 §2.5: positive length moves downward from baseline.
                        Some(off) => baseline + off + thickness * 0.5,
                        None => {
                            let below = if font_underline_below > 0.0 {
                                font_underline_below
                            } else {
                                thickness.max(1.0)
                            };
                            baseline + below + thickness * 0.5
                        }
                    };
                    push_merged(
                        &mut lines,
                        Decoration {
                            run,
                            first_run,
                            last_run,
                            line: TextDecorationLine::Underline,
                            foreground: !underlined,
                            x0,
                            x1,
                            center_y,
                            thickness,
                            style: decl.style,
                            paint: decl.paint,
                        },
                    );
                    underlined = true;
                }
                if decl.line.has_line_through() {
                    let above = if font_strike_above > 0.0 {
                        font_strike_above
                    } else {
                        glyph.font_size * 0.3
                    };
                    let center_y = baseline - above + thickness * 0.5;
                    push_merged(
                        &mut lines,
                        Decoration {
                            run,
                            first_run,
                            last_run,
                            line: TextDecorationLine::LineThrough,
                            foreground: !struck,
                            x0,
                            x1,
                            center_y,
                            thickness,
                            style: decl.style,
                            paint: decl.paint,
                        },
                    );
                    struck = true;
                }
            }
        }
        Decorations(lines)
    }
}

#[cfg(test)]
#[path = "text_decoration_tests.rs"]
mod tests;
