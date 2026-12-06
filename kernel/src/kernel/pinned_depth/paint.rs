//! Tri-state own-paint classification for pinned-depth surfaces (LLP 1123 D14).

use super::super::area::{self, Space};
use crate::arena::NodeArena;
use crate::generated::{
    BackgroundClip, BorderStyle, NodeType, PositionType, PropId, StyleId, Visibility,
};
use crate::style::{BackdropOp, Color, ColorValue};

/// Whether a single surface paints a visible surface across its painted box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaintKind {
    Empty,
    Visible,
    HostDependent,
}

/// Separate visible and host-dependent paint boxes of one node (`[top, right, bottom, left]` inset
/// from the node's border box). Keeping them separate lets an inset `Visible` background coexist
/// with a full-box `HostDependent` border or replaced element instead of masking it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PaintBoxes {
    pub(super) visible: Option<[f32; 4]>,
    pub(super) host_dependent: Option<[f32; 4]>,
}

impl PaintBoxes {
    const EMPTY: Self = Self {
        visible: None,
        host_dependent: None,
    };

    const VISIBLE_FULL: Self = Self {
        visible: Some([0.0; 4]),
        host_dependent: None,
    };
}

/// Tri-state own-paint predicate for `slot`, returning separate insets for provably visible paint
/// and any enclosing host-dependent paint (`[0.0; 4]` for a border-box fill).
pub(super) fn own_paint(arena: &NodeArena, slot: u32, space: &Space) -> PaintBoxes {
    if arena.computed_source(slot, StyleId::Visibility).visibility != Visibility::Visible {
        return PaintBoxes::EMPTY;
    }
    let eff = arena.effective_style(slot);
    let s = &*eff;
    if s.opacity <= 0.0 {
        return PaintBoxes::EMPTY;
    }
    if arena.props(slot).str(PropId::BackgroundMaterial).is_some() {
        return PaintBoxes::VISIBLE_FULL;
    }
    let has_backdrop = s.mask.has(StyleId::BackdropFilter)
        && s.backdrop_filter.0.iter().any(|op| match *op {
            BackdropOp::Blur(r) => r > 0.0,
            BackdropOp::Saturate(v) => (v - 1.0).abs() > 1e-4,
        });
    if has_backdrop {
        return PaintBoxes::VISIBLE_FULL;
    }
    let mut bg_kind = PaintKind::Empty;
    let text_color = arena.computed_source(slot, StyleId::TextColor).text_color;
    if s.background_clip != BackgroundClip::Text {
        let bg = s.background_color.unwrap_or(text_color);
        bg_kind = combine_paint(bg_kind, color_paint(bg));
        if bg_kind != PaintKind::Visible {
            for layer in s.background_image.layers() {
                for stop in &layer.stops {
                    bg_kind = combine_paint(bg_kind, color_paint(stop.color));
                    if bg_kind == PaintKind::Visible {
                        break;
                    }
                }
                if bg_kind == PaintKind::Visible {
                    break;
                }
            }
        }
    }
    let bg_inset = match s.background_clip {
        BackgroundClip::BorderBox => [0.0; 4],
        BackgroundClip::PaddingBox => area::border(arena, slot),
        BackgroundClip::ContentBox => {
            let b = area::border(arena, slot);
            let [pl, pt, pr, pb] = arena.inset(slot).unwrap_or_default().padding;
            let [pt, pr, pb, pl] = if pl == 0.0 && pt == 0.0 && pr == 0.0 && pb == 0.0 {
                let env = super::super::owner::env_for(arena, slot, s);
                let basis = containing_block_width(arena, slot, space);
                let direction = arena.computed_source(slot, StyleId::Direction).direction;
                let [left, right] = s.physical(crate::style::sides::Pair::Padding, direction);
                [&s.padding_top, right, &s.padding_bottom, left]
                    .map(|d| d.at_basis(&env, basis).max(0.0))
            } else {
                [pt, pr, pb, pl]
            };
            [b[0] + pt, b[1] + pr, b[2] + pb, b[3] + pl]
        }
        BackgroundClip::Text => [0.0; 4],
    };
    if bg_kind == PaintKind::Visible && bg_inset == [0.0; 4] {
        return PaintBoxes::VISIBLE_FULL;
    }
    // Borders paint the whole border box only where solid/inset edges span across it; a thin
    // border on a transparent wrapper or a dashed/dotted border leaves unpainted gaps (D14).
    let f = arena.frame(slot);
    let widths = area::border(arena, slot);
    let styles = [
        s.border_style_top,
        s.border_style_right,
        s.border_style_bottom,
        s.border_style_left,
    ];
    let colors = s.border_colors(text_color);
    let edge_paint = |e: usize| {
        if widths[e] > 0.0 && matches!(styles[e], BorderStyle::Solid | BorderStyle::Inset) {
            color_paint(colors[e])
        } else {
            PaintKind::Empty
        }
    };
    let [pt, pr, pb, pl] = [edge_paint(0), edge_paint(1), edge_paint(2), edge_paint(3)];
    let spans_y = f.height > 0.0
        && ((pt != PaintKind::Empty && widths[0] >= f.height - 1e-3)
            || (pb != PaintKind::Empty && widths[2] >= f.height - 1e-3)
            || (pt != PaintKind::Empty
                && pb != PaintKind::Empty
                && widths[0] + widths[2] >= f.height - 1e-3));
    let spans_x = f.width > 0.0
        && ((pl != PaintKind::Empty && widths[3] >= f.width - 1e-3)
            || (pr != PaintKind::Empty && widths[1] >= f.width - 1e-3)
            || (pl != PaintKind::Empty
                && pr != PaintKind::Empty
                && widths[1] + widths[3] >= f.width - 1e-3));
    let mut border_kind = PaintKind::Empty;
    if spans_y {
        let y_kind = match (pt, pb) {
            (PaintKind::Visible, PaintKind::Visible) => PaintKind::Visible,
            (PaintKind::Visible, _) if widths[0] >= f.height - 1e-3 => PaintKind::Visible,
            (_, PaintKind::Visible) if widths[2] >= f.height - 1e-3 => PaintKind::Visible,
            _ => PaintKind::HostDependent,
        };
        border_kind = combine_paint(border_kind, y_kind);
    }
    if spans_x {
        let x_kind = match (pl, pr) {
            (PaintKind::Visible, PaintKind::Visible) => PaintKind::Visible,
            (PaintKind::Visible, _) if widths[3] >= f.width - 1e-3 => PaintKind::Visible,
            (_, PaintKind::Visible) if widths[1] >= f.width - 1e-3 => PaintKind::Visible,
            _ => PaintKind::HostDependent,
        };
        border_kind = combine_paint(border_kind, x_kind);
    }
    if border_kind == PaintKind::Visible {
        return PaintBoxes::VISIBLE_FULL;
    }
    let replaced = match arena.node_type(slot) {
        NodeType::Image => {
            if arena
                .props(slot)
                .str(PropId::ImageSource)
                .is_some_and(|src| !src.is_empty())
            {
                PaintKind::Visible
            } else {
                PaintKind::Empty
            }
        }
        NodeType::Video | NodeType::WebView => PaintKind::Visible,
        NodeType::Control
        | NodeType::NativeView
        | NodeType::TextInput
        | NodeType::Svg
        | NodeType::Canvas => PaintKind::HostDependent,
        _ => PaintKind::Empty,
    };
    if replaced == PaintKind::Visible {
        return PaintBoxes::VISIBLE_FULL;
    }
    let whole_host = combine_paint(border_kind, replaced) == PaintKind::HostDependent;
    let visible = (bg_kind == PaintKind::Visible).then_some(bg_inset);
    let host_dependent = if whole_host {
        Some([0.0; 4])
    } else if bg_kind == PaintKind::HostDependent {
        Some(bg_inset)
    } else {
        None
    };
    PaintBoxes {
        visible,
        host_dependent,
    }
}

fn containing_block_width(arena: &NodeArena, slot: u32, space: &Space) -> f32 {
    let pos = crate::style::top_layer::layout_position(arena, slot);
    let chain = super::geometry::cb_chain(arena, slot, space.root);
    let Some(&cb) = chain.len().checked_sub(2).and_then(|i| chain.get(i)) else {
        return space.size.0;
    };
    if pos == PositionType::Fixed
        && !crate::style::fixed::establishes_cb(arena, cb)
        && (space.root == Some(cb) || arena.blocks.holds(cb))
    {
        return arena.frame(cb).width.max(0.0);
    }
    let bw = area::border(arena, cb);
    let w = (arena.frame(cb).width - bw[1] - bw[3]).max(0.0);
    if matches!(pos, PositionType::Absolute | PositionType::Fixed) {
        w
    } else {
        let [pl, _, pr, _] = arena.inset(cb).unwrap_or_default().padding;
        (w - pl - pr).max(0.0)
    }
}

fn combine_paint(a: PaintKind, b: PaintKind) -> PaintKind {
    match (a, b) {
        (PaintKind::Visible, _) | (_, PaintKind::Visible) => PaintKind::Visible,
        (PaintKind::HostDependent, _) | (_, PaintKind::HostDependent) => PaintKind::HostDependent,
        (PaintKind::Empty, PaintKind::Empty) => PaintKind::Empty,
    }
}

fn color_paint(c: ColorValue) -> PaintKind {
    color_paint_depth(c, 0)
}

fn color_paint_depth(c: ColorValue, depth: u8) -> PaintKind {
    if depth >= 8 {
        return PaintKind::HostDependent;
    }
    match c {
        ColorValue::Fixed(col) => {
            if col.a() > 0 {
                PaintKind::Visible
            } else {
                PaintKind::Empty
            }
        }
        ColorValue::LightDark(a, b) => match (a.a() > 0, b.a() > 0) {
            (true, true) => PaintKind::Visible,
            (false, false) => PaintKind::Empty,
            _ => PaintKind::HostDependent,
        },
        ColorValue::Wide(id) => match crate::style::wide::wide(id) {
            Some(w) => match (w.half(false).alpha > 0.0, w.half(true).alpha > 0.0) {
                (true, true) => PaintKind::Visible,
                (false, false) => PaintKind::Empty,
                _ => PaintKind::HostDependent,
            },
            None => PaintKind::HostDependent,
        },
        ColorValue::Role(id) => {
            if let Some(ov) = crate::style::roles::painted_override(c).filter(|o| *o != c) {
                return color_paint_depth(ov, depth + 1);
            }
            if crate::style::roles::role_of(id).is_none() {
                return PaintKind::Empty;
            }
            let (fl, fd) = match crate::style::roles::role_fallback(id) {
                ColorValue::LightDark(l, d) => (l, d),
                ColorValue::Fixed(f) => (f, f),
                _ => (Color::TRANSPARENT, Color::TRANSPARENT),
            };
            let l = crate::style::roles::reported(c, false).unwrap_or(fl);
            let d = crate::style::roles::reported(c, true).unwrap_or(fd);
            match (l.a() > 0, d.a() > 0) {
                (true, true) => PaintKind::Visible,
                (false, false) => PaintKind::Empty,
                _ => PaintKind::HostDependent,
            }
        }
        ColorValue::Platform(id) => {
            let Some(p) = crate::style::roles::platform(id) else {
                return PaintKind::Empty;
            };
            if p.ios.is_some() || p.macos.is_some() || p.web.is_some() {
                PaintKind::HostDependent
            } else {
                color_paint_depth(p.fallback, depth + 1)
            }
        }
        ColorValue::Profiled(id) => match crate::style::profiled::profiled(id) {
            Some(p) if p.alpha <= 0.0 => PaintKind::Empty,
            None => PaintKind::Empty,
            Some(_) => PaintKind::HostDependent,
        },
        ColorValue::Moving(_, a) => {
            if a > 0 {
                PaintKind::Visible
            } else {
                PaintKind::Empty
            }
        }
    }
}
