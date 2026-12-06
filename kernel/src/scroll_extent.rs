//! How far a scroll container scrolls, from its last layout: the range a scroll timeline runs over
//! (`timeline/place.rs`), and where the band a scroller passes lies against its content (LLP 1123
//! D9, `kernel/area.rs`).
use crate::arena::NodeArena;
use crate::generated::Overflow;
use crate::id::NodeFlags;
use crate::style::{fixed::establishes_cb, top_layer::layout_position};
use crate::{NodeType, PositionType, StyleId};

/// How far `scroller`'s scrollable overflow reaches past its scrollport on each physical edge, top
/// right bottom left, as laid out with its scroll offsets at zero, on each axis its host presents
/// as scrolling (`area::scroll_axes`): its scroll range, past the end edge or, on an axis whose
/// content the layout flowed from its end (`NodeArena::content_reversed`), past the start edge.
/// An axis that only clips shows its content at the port's extent, so nothing lies past it there.
pub(crate) fn scroll_ranges(arena: &NodeArena, scroller: u32) -> [f32; 4] {
    let [x_reversed, y_reversed] = arena.content_reversed(scroller);
    let (x_scrolls, y_scrolls) = crate::kernel::area::scroll_axes(arena, scroller);
    let range = |scrolls: bool, x: bool| match scrolls {
        true => scroll_max(arena, scroller, x).max(0.0) as f32,
        false => 0.0,
    };
    let (x, y) = (range(x_scrolls, true), range(y_scrolls, false));
    let on = |reversed: bool, range: f32| match reversed {
        true => [range, 0.0],
        false => [0.0, range],
    };
    let ([left, right], [top, bottom]) = (on(x_reversed, x), on(y_reversed, y));
    [top, right, bottom, left]
}

/// How far `scroller` scrolls on the axis: its scrollable overflow less its
/// scrollport; for a root the page scrolls, everything laid out below it
/// down to a box that clips or scrolls, less the viewport.
pub(crate) fn scroll_max(arena: &NodeArena, scroller: u32, x: bool) -> f64 {
    let frame = arena.frame(scroller);
    let axis = |w: f32, h: f32| if x { w } else { h };
    let (start, port) = scrollport(arena, scroller, x);
    let extent = if scrolls(arena, scroller) {
        // Taffy's block containers do not always count the end padding in
        // their scrollable overflow; CSS's `scrollWidth` does. Floor it with
        // each in-flow child's extent and that padding.
        let (w, h) = arena.content(scroller);
        let pad = arena.inset(scroller).map(|i| i.padding).unwrap_or_default();
        // Taffy's overflow already counts from the padding box's scroll origin, at the end of
        // an axis whose content it flowed from the end. Measure the children's border boxes
        // from that same edge.
        let reversed = arena.content_reversed(scroller)[usize::from(!x)];
        // A multi-column box's own edges are its columns' as the cutter placed them, which its
        // published content keeps only rightward and downward (LLP 1093 D10.8) and an extended
        // box's place moves; under `rtl` its children's frames give what lies leftward
        let multicol = arena
            .frag
            .multicol
            .get(&scroller)
            .and_then(|cut| cut.overflow);
        let mut extent = match multicol {
            Some(_) if x && reversed => port,
            Some(rect) => f64::from(axis(rect.right, rect.bottom)),
            None => f64::from(axis(w, h)),
        };
        let scroller_id = arena.local_id(scroller);
        for &child in arena.children(scroller) {
            if arena.blocks.holds(child) || arena.flags(child).has(NodeFlags::HIDDEN) {
                continue;
            }
            let pos = crate::style::top_layer::layout_position(arena, child);
            // Viewport-fixed boxes (and fixed boxes whose CB is outside this scroller)
            // never add to a scroller's scrollable overflow (LLP 1083.001 D2).
            if pos == crate::PositionType::Fixed
                && crate::style::fixed::containing_block(arena, child)
                    != Some(crate::FixedContainingBlock::Ancestor(scroller_id))
            {
                continue;
            }
            let c = arena.frame(child);
            let end = if pos.is_out_of_flow() {
                0.0
            } else {
                match reversed {
                    true => axis(pad[0], pad[1]),
                    false => axis(pad[2], pad[3]),
                }
            };
            let far = if reversed {
                start + port - f64::from(axis(c.x, c.y))
            } else {
                f64::from(axis(c.x + c.width, c.y + c.height)) - start
            };
            // A box that ignores keeps its place, which the end padding follows, and overflows
            // that by what it takes, as a box that overflows its place does (LLP 1123 D4)
            let [dx, dy, dw, dh] =
                (arena.observations.taken(child)).map_or([0.0; 4], |t| t.frame());
            let past = f64::from(match reversed {
                true => -axis(dx, dy),
                false => axis(dx + dw, dy + dh),
            });
            extent = extent.max(far).max(far - past + f64::from(end));
        }
        descendant_reach(arena, scroller, x, Some((start, port, reversed)), extent)
    } else {
        let base = f64::from(axis(frame.width, frame.height));
        descendant_reach(arena, scroller, x, None, base)
    };
    extent - port
}

const ID: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn has_transform(s: &crate::StyleProps) -> bool {
    let m = &s.mask;
    (m.has(StyleId::Transform) && !s.transform.0.is_empty())
        || m.has(StyleId::Translate)
        || m.has(StyleId::TranslatePercent)
        || m.has(StyleId::Rotate)
        || m.has(StyleId::Scale)
}

/// Clip a convex polygon to `[lo, hi]` along `x` (`true` = x, `false` = y).
fn clip_axis(mut poly: Vec<(f64, f64)>, x: bool, lo: f64, hi: f64) -> Vec<(f64, f64)> {
    if hi <= lo {
        return Vec::new();
    }
    let c = |p: (f64, f64)| if x { p.0 } else { p.1 };
    for (s, b) in [(1.0, lo), (-1.0, hi)] {
        let Some(&mut mut p) = poly.last_mut() else {
            break;
        };
        let (mut pi, mut out) = (s * c(p) >= s * b, Vec::with_capacity(poly.len() + 1));
        for &q in &poly {
            let qi = s * c(q) >= s * b;
            if pi != qi && c(q) != c(p) {
                let t = ((b - c(p)) / (c(q) - c(p))).clamp(0.0, 1.0);
                out.push(if x {
                    (b, p.1 + t * (q.1 - p.1))
                } else {
                    (p.0 + t * (q.0 - p.0), b)
                });
            }
            if qi {
                out.push(q);
            }
            (p, pi) = (q, qi);
        }
        poly = out;
    }
    poly
}

#[derive(Default)]
struct Anc {
    origin: (f32, f32),
    to_parent: [f64; 6],
    cb_parent: usize,
    clip: Option<(bool, f64, f64)>,
    cb: (bool, bool),
    clipped_both: bool,
    has_tf: bool,
}

/// Scrollable reach of descendants inside `scroller` along `x`, following each
/// box's containing-block chain so `fixed`/`absolute` boxes escape clips above
/// their containing block and single-axis clips apply in local space before
/// ancestor transforms (CSS Overflow 3 §2.2, §3.1; CSS Transforms 1 §2).
fn descendant_reach(
    arena: &NodeArena,
    scroller: u32,
    x: bool,
    scrolling: Option<(f64, f64, bool)>,
    mut extent: f64,
) -> f64 {
    let frame = arena.frame(scroller);
    let (origin, port, reversed) =
        scrolling.unwrap_or((f64::from(if x { frame.x } else { frame.y }), 0.0, false));
    let fcb = establishes_cb(arena, scroller) || arena.blocks.holds(scroller);
    let acb =
        fcb || layout_position(arena, scroller) != PositionType::Static || arena.is_root(scroller);
    let mut path = vec![Anc {
        to_parent: ID,
        cb: (fcb, acb),
        ..Default::default()
    }];
    let mut stack: Vec<Option<u32>> = arena.children(scroller).iter().map(|&c| Some(c)).collect();
    let map = |t: [f64; 6], (px, py): (f64, f64)| {
        (t[0] * px + t[2] * py + t[4], t[1] * px + t[3] * py + t[5])
    };
    let finite = |s: &[(f64, f64)]| s.iter().all(|(a, b)| a.is_finite() && b.is_finite());
    while let Some(step) = stack.pop() {
        let Some(slot) = step else {
            path.pop();
            continue;
        };
        if arena.blocks.holds(slot)
            || arena.flags(slot).has(NodeFlags::HIDDEN)
            || arena.node_type(slot).is_svg_element()
        {
            continue;
        }
        let pos = layout_position(arena, slot);
        let Some(cb_idx) = (match pos {
            PositionType::Fixed => path.iter().rposition(|a| a.cb.0),
            PositionType::Absolute => path.iter().rposition(|a| a.cb.1),
            _ => Some(path.len() - 1),
        }) else {
            continue;
        };
        let p = &path[cb_idx];
        let (f, style) = (arena.frame(slot), arena.style(slot));
        let own_tf = has_transform(style);
        let has_tf = own_tf || p.has_tf;
        let mut to_parent = if !p.clipped_both && own_tf {
            arena.box_transform(slot, style, f.width, f.height).matrix
        } else {
            ID
        };
        to_parent[4] += f64::from(f.x - p.origin.0);
        to_parent[5] += f64::from(f.y - p.origin.1);
        if !p.clipped_both
            && (scrolling.is_none() || has_tf || cb_idx + 1 != path.len())
            && (scrolling.is_some() || (f.width > 0.0 && f.height > 0.0))
        {
            let (w, h) = (f64::from(f.width), f64::from(f.height));
            let mut poly = vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
            let (mut t, mut at) = (to_parent, cb_idx);
            loop {
                poly.iter_mut().for_each(|pt| *pt = map(t, *pt));
                if at == 0 || poly.is_empty() || !finite(&poly) {
                    break;
                }
                if let Some((ax, lo, hi)) = path[at].clip {
                    poly = clip_axis(poly, ax, lo, hi);
                }
                (t, at) = (path[at].to_parent, path[at].cb_parent);
            }
            if !poly.is_empty() && finite(&poly) {
                let v = poly.iter().map(|&(qx, qy)| if x { qx } else { qy });
                let far = if reversed {
                    origin + port - v.fold(f64::INFINITY, f64::min)
                } else {
                    v.fold(f64::NEG_INFINITY, f64::max) - origin
                };
                extent = extent.max(far);
            }
        }
        if arena.node_type(slot) == NodeType::Svg || arena.children(slot).is_empty() {
            continue;
        }
        let (ox, oy) = crate::kernel::area::overflow(arena, slot);
        let (cx, cy) = (ox != Overflow::Visible, oy != Overflow::Visible);
        let clipped_both = p.clipped_both || (cx && cy);
        let fixed_cb = establishes_cb(arena, slot);
        let abs_cb = fixed_cb || pos != PositionType::Static;
        let esc = |own: bool, sel: fn(&Anc) -> bool| {
            !own && path
                .iter()
                .rev()
                .find(|a| sel(a))
                .is_some_and(|a| !a.clipped_both)
        };
        if clipped_both && !esc(fixed_cb, |a| a.cb.0) && !esc(abs_cb, |a| a.cb.1) {
            continue;
        }
        let clip = (!clipped_both && (cx || cy)).then(|| {
            let [bl, bt, br, bb] = arena.inset(slot).map(|i| i.border).unwrap_or_else(|| {
                let [t, r, b, l] = style.border_widths_in(&arena.env_of(slot));
                [l, t, r, b]
            });
            let (lo, hi) = if cx {
                (bl, f.width - br)
            } else {
                (bt, f.height - bb)
            };
            (cx, f64::from(lo), f64::from(hi))
        });
        path.push(Anc {
            origin: (f.x, f.y),
            to_parent,
            cb_parent: cb_idx,
            clip,
            cb: (fixed_cb, abs_cb),
            clipped_both,
            has_tf,
        });
        stack.push(None);
        stack.extend(arena.children(slot).iter().map(|&c| Some(c)));
    }
    debug_assert_eq!(path.len(), 1);
    extent
}

/// The scrollport's start on the axis, in the layout's space at offset
/// zero, and its length: a box's padding box, or the viewport for a root
/// the page scrolls.
pub(crate) fn scrollport(arena: &NodeArena, scroller: u32, x: bool) -> (f64, f64) {
    let frame = arena.frame(scroller);
    if !scrolls(arena, scroller) {
        let env = arena.env();
        let (origin, length) = if x {
            (frame.x, env.viewport_width)
        } else {
            (frame.y, env.viewport_height)
        };
        return (origin as f64, length as f64);
    }
    let port = arena.scrollport(scroller).unwrap_or(frame);
    if x {
        (f64::from(port.x), f64::from(port.width))
    } else {
        (f64::from(port.y), f64::from(port.height))
    }
}

/// Whether `slot` is a scroll container: `overflow` other than `visible`
/// or `clip` on either axis, as `position: sticky` finds its scroller.
pub(crate) fn scrolls(arena: &NodeArena, slot: u32) -> bool {
    let s = arena.style(slot);
    !matches!(s.overflow_x, Overflow::Visible | Overflow::Clip)
        || !matches!(s.overflow_y, Overflow::Visible | Overflow::Clip)
        || (!s.mask.has(crate::StyleId::OverflowY) && arena.node_type(slot).scrolls_by_default())
}
