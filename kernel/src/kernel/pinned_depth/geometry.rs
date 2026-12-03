//! Coordinate mapping, axis-aligned transforms, and clip rectangles for pinned depth (LLP 1123 D14).

use super::super::area::{self, Space};
use crate::arena::NodeArena;
use crate::generated::{Overflow, PositionType, StyleId, StyleProps};
use crate::style::Dimension;
use crate::Kernel;

/// A rectangle `[x0, y0, x1, y1]` in a common coordinate space.
pub(super) type Rect = [f32; 4];

/// Pure translation and axis-aligned scale (`x' = sx * x + tx`, `y' = sy * y + ty`).
#[derive(Clone, Copy, Debug)]
pub(super) struct AxisTransform {
    sx: f32,
    sy: f32,
    tx: f32,
    ty: f32,
}

impl AxisTransform {
    const IDENTITY: Self = Self {
        sx: 1.0,
        sy: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn compose(self, inner: Self) -> Self {
        Self {
            sx: self.sx * inner.sx,
            sy: self.sy * inner.sy,
            tx: self.sx * inner.tx + self.tx,
            ty: self.sy * inner.ty + self.ty,
        }
    }

    fn invert(self) -> Option<Self> {
        if self.sx.abs() <= 1e-6 || self.sy.abs() <= 1e-6 {
            return None;
        }
        Some(Self {
            sx: 1.0 / self.sx,
            sy: 1.0 / self.sy,
            tx: -self.tx / self.sx,
            ty: -self.ty / self.sy,
        })
    }

    pub(super) fn map_rect(self, r: Rect) -> Option<Rect> {
        let (x0, x1) = (self.sx * r[0] + self.tx, self.sx * r[2] + self.tx);
        let (y0, y1) = (self.sy * r[1] + self.ty, self.sy * r[3] + self.ty);
        let (x0, x1) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (y0, y1) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        (x1 > x0 && y1 > y0 && x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite())
            .then_some([x0, y0, x1, y1])
    }
}

/// Relative axis-aligned transform mapping `from_slot`'s local coordinates into `to_slot`'s local
/// coordinates, cancelling any transform on shared containing-block ancestors.
pub(super) fn relative_transform(
    kernel: &Kernel,
    from_slot: u32,
    to_slot: u32,
    space: &Space,
) -> Option<AxisTransform> {
    let arena = &kernel.arena;
    let from_chain = cb_chain(arena, from_slot, space.root);
    let to_chain = cb_chain(arena, to_slot, space.root);
    let common = from_chain
        .iter()
        .zip(&to_chain)
        .take_while(|(a, b)| a == b)
        .count();
    let mut from_tf = AxisTransform::IDENTITY;
    for &node in &from_chain[common..] {
        let s = arena.effective_style(node);
        from_tf = from_tf.compose(node_axis_transform(kernel, node, &s, space)?);
    }
    let mut to_tf = AxisTransform::IDENTITY;
    for &node in &to_chain[common..] {
        let s = arena.effective_style(node);
        to_tf = to_tf.compose(node_axis_transform(kernel, node, &s, space)?);
    }
    Some(to_tf.invert()?.compose(from_tf))
}

/// Whether `s` has a non-rectangular clip (`clip-path` or `mask-image`).
fn has_non_rect_clip(s: &StyleProps) -> bool {
    (s.mask.has(StyleId::ClipPath) && s.rare.clip_path != Default::default())
        || (s.mask.has(StyleId::MaskImage) && s.rare.mask_image != Default::default())
}

/// Whether `slot` or any DOM ancestor inside `root` carries a non-rectangular `clip-path` or
/// `mask-image`.
fn dom_has_non_rect_clip(arena: &NodeArena, slot: u32, root: Option<u32>) -> bool {
    let mut cur = Some(slot);
    while let Some(a) = cur {
        let s = arena.effective_style(a);
        if has_non_rect_clip(&s) {
            return true;
        }
        drop(s);
        if root == Some(a) || arena.blocks.holds(a) || arena.is_root(a) {
            break;
        }
        cur = arena.parent(a);
    }
    false
}

/// Whether `anc` is a strict DOM ancestor of `desc` within `root`.
fn is_dom_ancestor(arena: &NodeArena, anc: u32, desc: u32, root: Option<u32>) -> bool {
    let mut cur = arena.parent(desc);
    while let Some(a) = cur {
        if a == anc {
            return true;
        }
        if root == Some(a) || arena.blocks.holds(a) || arena.is_root(a) {
            break;
        }
        cur = arena.parent(a);
    }
    false
}

/// Axes along which `node`'s overflow clip must stay unclipped because a shared scroll container
/// moving both the surface and the target port lies at or below `node` in the DOM tree (leaving
/// scroll-0 content coordinates unshifted along that axis).
fn unclipped_axes_at(
    arena: &NodeArena,
    node: u32,
    shared_scrollers: &[u32],
    root: Option<u32>,
) -> (bool, bool) {
    let mut mask = (false, false);
    for &sc in shared_scrollers {
        if sc == node || is_dom_ancestor(arena, node, sc, root) {
            let (sx, sy) = area::scroll_axes(arena, sc);
            mask.0 |= sx;
            mask.1 |= sy;
            if mask == (true, true) {
                break;
            }
        }
    }
    mask
}

/// Overflow clip rectangle of `node` in `node`'s own layout coordinates. Axes in `unclipped_axes`
/// stay unclipped because a shared scroll container at or below `node` scrolls both the surface
/// and the target port together through `node`'s clip.
fn overflow_clip_rect(
    arena: &NodeArena,
    node: u32,
    space: &Space,
    unclipped_axes: (bool, bool),
) -> Option<(Rect, bool)> {
    let (ox, oy) = area::overflow(arena, node);
    if ox == Overflow::Visible && oy == Overflow::Visible {
        return None;
    }
    let clip_x = ox != Overflow::Visible && !unclipped_axes.0;
    let clip_y = oy != Overflow::Visible && !unclipped_axes.1;
    if !clip_x && !clip_y {
        return None;
    }
    let (sw, sh) = space.size;
    let edges = if area::scroll_view(arena, node) {
        space.port_edges(arena, node)
    } else {
        space.padding_edges(arena, node)
    };
    let mut c = [edges[3], edges[0], sw - edges[1], sh - edges[2]];
    let both = clip_x && clip_y;
    if !clip_x {
        c[0] = -1e9;
        c[2] = 1e9;
    }
    if !clip_y {
        c[1] = -1e9;
        c[3] = 1e9;
    }
    Some((c, both))
}

/// Whether `rect` enters any rounded corner quadrant of `node`'s clipping padding box `clip_rect`.
fn enters_rounded_corner(arena: &NodeArena, node: u32, rect: Rect, clip_rect: Rect) -> bool {
    let f = arena.frame(node);
    if f.width <= 0.0 || f.height <= 0.0 {
        return false;
    }
    let s = arena.effective_style(node);
    let env = super::super::owner::env_for(arena, node, &s);
    let bw = area::border(arena, node);
    let corner = |d: &Dimension| {
        (
            d.at_basis(&env, f.width).max(0.0),
            d.at_basis(&env, f.height).max(0.0),
        )
    };
    let (mut tl, mut tr, mut br, mut bl) = (
        corner(&s.border_radius_top_left),
        corner(&s.border_radius_top_right),
        corner(&s.border_radius_bottom_right),
        corner(&s.border_radius_bottom_left),
    );
    if tl.0 <= 1e-3 && tr.0 <= 1e-3 && br.0 <= 1e-3 && bl.0 <= 1e-3 {
        return false;
    }
    // CSS Backgrounds 3 §5.5 overlapping corner scaling.
    let mut scale = 1.0f32;
    for (sum, side) in [
        (tl.0 + tr.0, f.width),
        (bl.0 + br.0, f.width),
        (tl.1 + bl.1, f.height),
        (tr.1 + br.1, f.height),
    ] {
        if sum > side && sum > 0.0 {
            scale = scale.min(side / sum);
        }
    }
    for r in [&mut tl, &mut tr, &mut br, &mut bl] {
        r.0 *= scale;
        r.1 *= scale;
    }
    // Inner padding-box corner radii subtract the adjacent border widths.
    let (tlx, tly) = ((tl.0 - bw[3]).max(0.0), (tl.1 - bw[0]).max(0.0));
    let (trx, try_) = ((tr.0 - bw[1]).max(0.0), (tr.1 - bw[0]).max(0.0));
    let (brx, bry) = ((br.0 - bw[1]).max(0.0), (br.1 - bw[2]).max(0.0));
    let (blx, bly) = ((bl.0 - bw[3]).max(0.0), (bl.1 - bw[2]).max(0.0));
    (tlx > 1e-3
        && tly > 1e-3
        && rect[0] < clip_rect[0] + tlx - 1e-3
        && rect[1] < clip_rect[1] + tly - 1e-3)
        || (trx > 1e-3
            && try_ > 1e-3
            && rect[2] > clip_rect[2] - trx + 1e-3
            && rect[1] < clip_rect[1] + try_ - 1e-3)
        || (brx > 1e-3
            && bry > 1e-3
            && rect[2] > clip_rect[2] - brx + 1e-3
            && rect[3] > clip_rect[3] - bry + 1e-3)
        || (blx > 1e-3
            && bly > 1e-3
            && rect[0] < clip_rect[0] + blx - 1e-3
            && rect[3] > clip_rect[3] - bly + 1e-3)
}

/// Map `src`'s painted rectangle into the target port's local coordinates (`dst_chain.last()`),
/// cancelling shared ancestor transforms and applying the effective rendering clips of both `src`
/// and the port. Returns `None` when a relative transform or clip cannot be represented as a
/// rectangle or clips the surface empty.
pub(super) fn surface_rect_in_port(
    kernel: &Kernel,
    src: u32,
    dst_chain: &[u32],
    shared_scrollers: &[u32],
    corner_bounds: Option<Rect>,
    space: &Space,
    paint_inset: [f32; 4],
) -> Option<Rect> {
    let arena = &kernel.arena;
    let dst_slot = *dst_chain.last()?;
    if dom_has_non_rect_clip(arena, src, space.root)
        || dom_has_non_rect_clip(arena, dst_slot, space.root)
    {
        return None;
    }
    let f = arena.frame(src);
    if f.width <= 0.0 || f.height <= 0.0 {
        return None;
    }
    let r0 = [
        f.x + space.origin.0 + paint_inset[3],
        f.y + space.origin.1 + paint_inset[0],
        f.x + space.origin.0 + f.width - paint_inset[1],
        f.y + space.origin.1 + f.height - paint_inset[2],
    ];
    if r0[2] <= r0[0] || r0[3] <= r0[1] {
        return None;
    }
    let src_chain = cb_chain(arena, src, space.root);
    let common = dst_chain
        .iter()
        .zip(&src_chain)
        .take_while(|(a, b)| a == b)
        .count();
    let src_tail = &src_chain[common..];
    let dst_tail = &dst_chain[common..];

    let mut src_tf = AxisTransform::IDENTITY;
    let mut src_clips: Vec<(u32, AxisTransform, Rect, bool)> = Vec::new();
    for (idx, &node) in src_tail.iter().enumerate() {
        let is_self = idx + 1 == src_tail.len();
        let s = arena.effective_style(node);
        src_tf = src_tf.compose(node_axis_transform(kernel, node, &s, space)?);
        drop(s);
        if !is_self {
            let unclipped = unclipped_axes_at(arena, node, shared_scrollers, space.root);
            if let Some((c, both)) = overflow_clip_rect(arena, node, space, unclipped) {
                src_clips.push((node, src_tf, c, both));
            }
        }
    }
    let mut dst_tf = AxisTransform::IDENTITY;
    let mut dst_clips: Vec<(u32, AxisTransform, Rect, bool)> = Vec::new();
    for (idx, &node) in dst_tail.iter().enumerate() {
        let is_self = idx + 1 == dst_tail.len();
        let s = arena.effective_style(node);
        dst_tf = dst_tf.compose(node_axis_transform(kernel, node, &s, space)?);
        drop(s);
        if !is_self {
            let unclipped = unclipped_axes_at(arena, node, shared_scrollers, space.root);
            if let Some((c, both)) = overflow_clip_rect(arena, node, space, unclipped) {
                dst_clips.push((node, dst_tf, c, both));
            }
        }
    }
    let inv_dst_tf = dst_tf.invert()?;
    let port_in_shared = corner_bounds.and_then(|b| dst_tf.map_rect(b));

    let mut r_shared = src_tf.map_rect(r0)?;
    for (node, tf, c, both) in src_clips.into_iter().chain(dst_clips) {
        let mapped_c = tf.map_rect(c)?;
        r_shared = intersect(r_shared, mapped_c)?;
        if both {
            let check = match port_in_shared {
                Some(pb) => intersect(r_shared, pb),
                None => Some(r_shared),
            };
            if let Some(rc) = check {
                let local_r = tf.invert()?.map_rect(rc)?;
                if enters_rounded_corner(arena, node, local_r, c) {
                    return None;
                }
            }
        }
    }

    let shared = &dst_chain[..common];
    let mut r_cur = r_shared;
    let mut port_cur = port_in_shared;
    let mut up_tf = AxisTransform::IDENTITY;
    for idx in (0..common).rev() {
        let node = shared[idx];
        if node != src {
            let unclipped = unclipped_axes_at(arena, node, shared_scrollers, space.root);
            if let Some((c, both)) = overflow_clip_rect(arena, node, space, unclipped) {
                r_cur = intersect(r_cur, c)?;
                if both {
                    let check = match port_cur {
                        Some(pb) => intersect(r_cur, pb),
                        None => Some(r_cur),
                    };
                    if let Some(rc) = check {
                        if enters_rounded_corner(arena, node, rc, c) {
                            return None;
                        }
                    }
                }
            }
        }
        if shared[..idx].iter().any(|&anc| {
            let unclipped = unclipped_axes_at(arena, anc, shared_scrollers, space.root);
            overflow_clip_rect(arena, anc, space, unclipped).is_some()
        }) {
            let s = arena.effective_style(node);
            let tf = node_axis_transform(kernel, node, &s, space)?;
            r_cur = tf.map_rect(r_cur)?;
            port_cur = port_cur.and_then(|pb| tf.map_rect(pb));
            up_tf = tf.compose(up_tf);
        }
    }
    let r_final_shared = up_tf.invert()?.map_rect(r_cur)?;
    inv_dst_tf.map_rect(r_final_shared)
}

/// Containing-block ancestor chain from `space.root` (exclusive) down to `slot` (inclusive).
pub(super) fn cb_chain(arena: &NodeArena, slot: u32, root: Option<u32>) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut cur = slot;
    loop {
        chain.push(cur);
        if root == Some(cur) || arena.is_root(cur) {
            break;
        }
        let pos = crate::style::top_layer::layout_position(arena, cur);
        let next = match pos {
            PositionType::Fixed => {
                let mut anc = arena.parent(cur);
                let mut found = None;
                while let Some(a) = anc {
                    if crate::style::fixed::establishes_cb(arena, a)
                        || root == Some(a)
                        || arena.blocks.holds(a)
                    {
                        found = Some(a);
                        break;
                    }
                    anc = arena.parent(a);
                }
                found
            }
            PositionType::Absolute => {
                let mut anc = arena.parent(cur);
                let mut found = None;
                while let Some(a) = anc {
                    if crate::style::top_layer::layout_position(arena, a) != PositionType::Static
                        || crate::style::fixed::establishes_cb(arena, a)
                        || root == Some(a)
                        || arena.blocks.holds(a)
                        || arena.is_root(a)
                    {
                        found = Some(a);
                        break;
                    }
                    anc = arena.parent(a);
                }
                found
            }
            _ => arena.parent(cur),
        };
        match next {
            Some(a) => cur = a,
            None => break,
        }
    }
    chain.reverse();
    chain
}

fn node_axis_transform(
    kernel: &Kernel,
    slot: u32,
    s: &StyleProps,
    space: &Space,
) -> Option<AxisTransform> {
    let arena = &kernel.arena;
    let m = &s.mask;
    if s.translate_z != 0.0 || (m.has(StyleId::Perspective) && s.perspective > 0.0) {
        return None;
    }
    let rot_nonzero = m.has(StyleId::Rotate) && (s.rotate % 360.0).abs() > 1e-4;
    if rot_nonzero && s.rotate_axis.is_3d() {
        return None;
    }
    let lift = if arena.toolbar_slots.contains(slot) {
        super::super::keyboard::toolbar_lift(kernel, slot)
    } else {
        0.0
    };
    let has_tx = lift != 0.0
        || rot_nonzero
        || m.has(StyleId::Translate)
        || m.has(StyleId::TranslatePercent)
        || m.has(StyleId::Scale)
        || (m.has(StyleId::Transform) && !s.transform.0.is_empty());
    if !has_tx {
        return Some(AxisTransform::IDENTITY);
    }
    let f = arena.frame(slot);
    let (bx, by, bw, bh) = (
        f.x + space.origin.0,
        f.y + space.origin.1,
        f.width,
        f.height,
    );
    let env = super::super::owner::env_for(arena, slot, s);
    let ox = bx + s.transform_origin.x.at_basis(&env, bw);
    let oy = by + s.transform_origin.y.at_basis(&env, bh);
    // CSS Transforms 2 order in origin-centered coordinates: translate -> rotate -> scale -> transform.
    let mut mat = [
        1.0f32,
        0.0,
        0.0,
        1.0,
        s.translate.x + s.translate_percent.x * bw / 100.0,
        s.translate.y + s.translate_percent.y * bh / 100.0 - lift,
    ];
    if rot_nonzero {
        let angle = if s.rotate_axis.0[2] < 0.0 {
            -s.rotate
        } else {
            s.rotate
        };
        mat = crate::svg::transform::mul(mat, crate::svg::transform::rotate(angle));
    }
    if m.has(StyleId::Scale) {
        mat = crate::svg::transform::mul(mat, crate::svg::transform::scale(s.scale.x, s.scale.y));
    }
    if m.has(StyleId::Transform) {
        for tf in &s.transform.0 {
            mat = crate::svg::transform::mul(mat, tf.matrix());
        }
    }
    if mat[1].abs() > 1e-4 || mat[2].abs() > 1e-4 {
        return None;
    }
    let [sx, _, _, sy, tx, ty] = mat;
    if !sx.is_finite() || !sy.is_finite() || !tx.is_finite() || !ty.is_finite() {
        return None;
    }
    // T(ox, oy) * M * T(-ox, -oy)
    Some(AxisTransform {
        sx,
        sy,
        tx: ox + tx - sx * ox,
        ty: oy + ty - sy * oy,
    })
}

pub(super) fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = a[2].min(b[2]);
    let y1 = a[3].min(b[3]);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
}
