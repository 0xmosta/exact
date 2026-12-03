//! Pixel-aligned square borders need no scan conversion of their empty centre.
use super::*;

/// `mask` times `other`, coverage by coverage: an intersection.
pub(super) fn multiply(mask: &mut Mask, other: &Mask) {
    for (a, b) in mask.data_mut().iter_mut().zip(other.data()) {
        *a = ((*a as u16 * *b as u16 + 127) / 255) as u8;
    }
}

/// A border part's path for tiny-skia.
pub(crate) fn tiny_path(ops: &[PathOp]) -> Option<Path> {
    let mut b = PathBuilder::new();
    for op in ops {
        match *op {
            PathOp::Move(x, y) => b.move_to(x, y),
            PathOp::Line(x, y) => b.line_to(x, y),
            PathOp::Cubic(a, c, d, e, f, g) => b.cubic_to(a, c, d, e, f, g),
            PathOp::Close => b.close(),
        }
    }
    b.finish()
}

pub(super) fn solid(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(c[0], c[1], c[2], c[3]));
    p.anti_alias = true;
    p
}

/// Solid paint that stays on tiny-skia's lowp `SourceOver` path even when
/// `mask.is_none()` and `c[3] == 255`, matching masked AA edge rounding
/// byte-for-byte without materializing a full-frame clip mask.
pub(super) fn solid_source_over(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    if c[3] == 255 {
        // 1 ULP below 1.0 makes `Shader::is_opaque()` false while premultiplied
        // lowp quantization `(v * 255.0 + 0.5) as u16` stays identically `c`.
        let near_one = f32::from_bits(1.0_f32.to_bits() - 1);
        p.set_color(
            Color::from_rgba(
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
                near_one,
            )
            .expect("valid near-opaque RGBA"),
        );
    } else {
        p.set_color(Color::from_rgba8(c[0], c[1], c[2], c[3]));
    }
    p.anti_alias = true;
    p
}

impl Raster {
    /// Trim straight vertical sections of an axis-aligned rounded (or sharp)
    /// box that lie outside the active integer `pure_rect_clip()`. Trimming
    /// preserves every remaining corner curve and horizontal edge coordinate
    /// bit-for-bit, turning straight-body scroll crossings into fully inside
    /// draws and shrinking corner-arc crossings to a narrow corner strip.
    pub(super) fn trim_shape_to_pure_rect_clip(
        &self,
        shape: &Shape,
        dev: Transform,
        clip: Rect,
    ) -> Option<Shape> {
        if !self.has_active_clip()
            || shape.corners.is_some()
            || self.width > 8191
            || self.height > 8191
            || !dev.is_finite()
            || dev.kx != 0.0
            || dev.ky != 0.0
            || dev.sx <= 0.0
            || dev.sy <= 0.0
        {
            return None;
        }
        let (x, y, w, h) = shape.rect;
        if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
            return None;
        }
        if !shape
            .radii
            .iter()
            .all(|&(rx, ry)| rx.is_finite() && ry.is_finite() && rx >= 0.0 && ry >= 0.0)
        {
            return None;
        }
        let mut radii = crate::paint::border::normalized_radii(shape.radii, w, h);
        let old_top = y * dev.sy + dev.ty;
        let old_bot = (y + h) * dev.sy + dev.ty;
        if ![old_top, old_bot]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 8191.0)
        {
            return None;
        }
        let ct = clip.top();
        let cb = clip.bottom();
        let mut new_y = y;
        let mut new_y1 = y + h;
        let mut changed = false;

        // Trim top straight body if the top corner zone lies completely above `ct`.
        let top_r_dev = radii[0].1.max(radii[1].1) * dev.sy;
        let bot_r_dev = radii[2].1.max(radii[3].1) * dev.sy;
        if old_top + top_r_dev + 2.0 <= ct {
            let max_trim_top = (old_bot - bot_r_dev - 2.0).floor().min(ct);
            if max_trim_top > old_top + top_r_dev + 2.0 {
                let cand_y = (max_trim_top - dev.ty) / dev.sy;
                let cand_h = new_y1 - cand_y;
                if cand_h > 0.0
                    && cand_y + cand_h == new_y1
                    && cand_y * dev.sy + dev.ty == max_trim_top
                    && (cand_y + cand_h) * dev.sy + dev.ty == old_bot
                    && radii[2].1.max(radii[3].1) < cand_h
                {
                    new_y = cand_y;
                    radii[0] = (0.0, 0.0);
                    radii[1] = (0.0, 0.0);
                    changed = true;
                }
            }
        }

        // Trim bottom straight body if the bottom corner zone lies completely below `cb`.
        let cur_top = new_y * dev.sy + dev.ty;
        let cur_top_r_dev = radii[0].1.max(radii[1].1) * dev.sy;
        if old_bot - bot_r_dev - 2.0 >= cb {
            let min_trim_bot = (cur_top + cur_top_r_dev + 2.0).ceil().max(cb);
            if min_trim_bot < old_bot - bot_r_dev - 2.0 {
                let cand_y1 = (min_trim_bot - dev.ty) / dev.sy;
                let cand_h = cand_y1 - new_y;
                if cand_h > 0.0
                    && (new_y + cand_h) * dev.sy + dev.ty == min_trim_bot
                    && radii[0].1.max(radii[1].1) < cand_h
                {
                    new_y1 = cand_y1;
                    radii[2] = (0.0, 0.0);
                    radii[3] = (0.0, 0.0);
                    changed = true;
                }
            }
        }

        if !changed {
            return None;
        }
        let new_h = new_y1 - new_y;
        if new_h <= 0.0 {
            return None;
        }
        Some(Shape {
            rect: (x, new_y, w, new_h),
            radii,
            corners: None,
        })
    }

    /// Paint `path` clipped to the active `pure_rect_clip()` without
    /// materializing a full-frame `Mask`: save only the clipped-out strips in
    /// `(bounds ± 2px) \ clip`, paint directly on `target` with
    /// `solid_source_over` so lowp `SourceOver` rounding matches masked draws
    /// byte-for-byte, then restore those strips.
    pub(super) fn fill_path_under_pure_rect_clip(
        &mut self,
        path: &Path,
        dev: Transform,
        color: [u8; 4],
    ) -> bool {
        if !self.has_active_clip() || self.width > 8191 || self.height > 8191 || !dev.is_finite() {
            return false;
        }
        let Some(clip) = self.pure_rect_clip() else {
            return false;
        };
        let b = path.bounds();
        let mut corners = [
            Point::from_xy(b.left(), b.top()),
            Point::from_xy(b.right(), b.top()),
            Point::from_xy(b.left(), b.bottom()),
            Point::from_xy(b.right(), b.bottom()),
        ];
        dev.map_points(&mut corners);
        if corners.iter().any(|p| {
            !p.x.is_finite() || !p.y.is_finite() || p.x.abs() > 8191.0 || p.y.abs() > 8191.0
        }) {
            return false;
        }
        let min_x = corners.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let min_y = corners.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let max_x = corners
            .iter()
            .map(|p| p.x)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = corners
            .iter()
            .map(|p| p.y)
            .fold(f32::NEG_INFINITY, f32::max);
        let w = self.width as usize;
        let h = self.height as usize;
        let px0 = (min_x.floor() - 2.0).clamp(0.0, w as f32) as usize;
        let py0 = (min_y.floor() - 2.0).clamp(0.0, h as f32) as usize;
        let px1 = (max_x.ceil() + 2.0).clamp(0.0, w as f32) as usize;
        let py1 = (max_y.ceil() + 2.0).clamp(0.0, h as f32) as usize;
        let cl = (clip.left() as usize).min(w);
        let ct = (clip.top() as usize).min(h);
        let cr = (clip.right() as usize).min(w);
        let cb = (clip.bottom() as usize).min(h);
        if px1 <= cl || px0 >= cr || py1 <= ct || py0 >= cb || cl >= cr || ct >= cb {
            return true;
        }
        let my0 = py0.max(ct);
        let my1 = py1.min(cb);
        let strips = [
            (py0 < ct).then_some([px0, py0, px1, ct.min(py1)]),
            (py1 > cb).then_some([px0, cb.max(py0), px1, py1]),
            (px0 < cl && my0 < my1).then_some([px0, my0, cl.min(px1), my1]),
            (px1 > cr && my0 < my1).then_some([cr.max(px0), my0, px1, my1]),
        ];
        const MAX_STRIP_PIXELS: usize = 32_768;
        let strip_pixels: usize = strips
            .iter()
            .flatten()
            .map(|&[x0, y0, x1, y1]| (x1 - x0) * (y1 - y0))
            .sum();
        if strip_pixels > MAX_STRIP_PIXELS {
            return false;
        }
        let paint = if color[3] == 255 {
            solid_source_over(color)
        } else {
            solid(color)
        };
        let Some(dirty) = Rect::from_ltrb(
            px0.max(cl) as f32,
            py0.max(ct) as f32,
            px1.min(cr) as f32,
            py1.min(cb) as f32,
        ) else {
            return true;
        };
        let Some(target) = self.target.bounded_pixels(dirty, Transform::identity()) else {
            return true;
        };
        if strip_pixels == 0 {
            target.fill_path(path, &paint, FillRule::Winding, dev, None);
            return true;
        }
        let needed = strip_pixels * 4;
        self.clip_strip_scratch.clear();
        if self.clip_strip_scratch.capacity() < needed {
            self.clip_strip_scratch.reserve_exact(needed);
        }
        let stride = w * 4;
        {
            let data = target.data();
            for &[x0, y0, x1, y1] in strips.iter().flatten() {
                let row_bytes = (x1 - x0) * 4;
                for y in y0..y1 {
                    let off = y * stride + x0 * 4;
                    self.clip_strip_scratch
                        .extend_from_slice(&data[off..off + row_bytes]);
                }
            }
        }
        target.fill_path(path, &paint, FillRule::Winding, dev, None);
        {
            let data = target.data_mut();
            let mut cur = 0usize;
            for &[x0, y0, x1, y1] in strips.iter().flatten() {
                let row_bytes = (x1 - x0) * 4;
                for y in y0..y1 {
                    let off = y * stride + x0 * 4;
                    data[off..off + row_bytes]
                        .copy_from_slice(&self.clip_strip_scratch[cur..cur + row_bytes]);
                    cur += row_bytes;
                }
            }
        }
        true
    }

    pub(super) fn fill_square_border(&mut self, part: &BorderFill, dev: Transform) -> bool {
        let Some(((outer, outer_radii), (inner, inner_radii))) = part.ring else {
            return false;
        };
        let clip_bounds = if self.has_active_clip() {
            let Some(rect) = self.pure_rect_clip() else {
                return false;
            };
            [
                rect.left().max(0.0),
                rect.top().max(0.0),
                rect.right().min(self.width as f32),
                rect.bottom().min(self.height as f32),
            ]
        } else {
            [0.0, 0.0, self.width as f32, self.height as f32]
        };
        if part.clip.is_some()
            || part.ring_clip.is_some()
            || outer_radii != [(0., 0.); 4]
            || inner_radii != [(0., 0.); 4]
            || self.width > 8191
            || self.height > 8191
            || !dev.is_finite()
            || dev.kx != 0.
            || dev.ky != 0.
            || dev.sx <= 0.
            || dev.sy <= 0.
        {
            return false;
        }
        let bounds = |(x, y, w, h): Rect4| {
            [
                x * dev.sx + dev.tx,
                y * dev.sy + dev.ty,
                (x + w) * dev.sx + dev.tx,
                (y + h) * dev.sy + dev.ty,
            ]
        };
        let a = bounds(outer);
        let b = bounds(inner);
        if a.iter()
            .chain(b.iter())
            .any(|v| !v.is_finite() || v.abs() > 8191. || v.fract() != 0.)
            || b[0] < a[0]
            || b[1] < a[1]
            || b[2] > a[2]
            || b[3] > a[3]
            || b[0] > b[2]
            || b[1] > b[3]
        {
            return false;
        }
        // Integer shared edges have no partial coverage or overlapping ink.
        if part.color[3] == 0 {
            return true;
        }
        for [left, top, right, bottom] in [
            [a[0], a[1], a[2], b[1]],
            [a[0], b[3], a[2], a[3]],
            [a[0], b[1], b[0], b[3]],
            [b[2], b[1], a[2], b[3]],
        ] {
            let ix0 = left.max(clip_bounds[0]);
            let iy0 = top.max(clip_bounds[1]);
            let ix1 = right.min(clip_bounds[2]);
            let iy1 = bottom.min(clip_bounds[3]);
            if ix0 < ix1 && iy0 < iy1 {
                #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
                self.fill_solid_block(
                    ix0 as usize,
                    iy0 as usize,
                    ix1 as usize,
                    iy1 as usize,
                    part.color,
                );
                #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
                if let Some(rect) = Rect::from_ltrb(ix0, iy0, ix1, iy1) {
                    self.target.draw_rows(|target| {
                        target.fill_rect(rect, &solid(part.color), Transform::identity(), None);
                        iy0 as u32..iy1 as u32
                    });
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::border::border_fills;

    #[test]
    fn square_border_pixels_match_rings_with_alpha_clipping_and_dpi() {
        for scale in [1., 1.25, 1.5, 2.] {
            for widths in [[4.; 4], [0., 0., 4., 0.], [8., 4., 12., 0.], [20.; 4]] {
                for alpha in [0, 83, 255] {
                    for origin in [(-8., -4.), (4., 8.), (32., 24.)] {
                        let shape = Shape::rect((origin.0, origin.1, 40., 40.));
                        for part in border_fills(&shape, widths, [[17, 71, 183, alpha]; 4]) {
                            let mut actual = Raster::new();
                            actual.begin(60., 60., scale);
                            let mut expected = Raster::new();
                            expected.begin(60., 60., scale);
                            let path = tiny_path(&part.region).unwrap();
                            let dev = actual.device(Transform::identity());
                            assert!(actual.fill_square_border(&part, dev));
                            expected.target.pixels().unwrap().fill_path(
                                &path,
                                &solid(part.color),
                                FillRule::EvenOdd,
                                dev,
                                None,
                            );
                            assert_eq!(
                                actual.finish().unwrap().data(),
                                expected.finish().unwrap().data(),
                                "scale={scale} widths={widths:?} origin={origin:?} alpha={alpha}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn square_border_under_integer_rect_clip_matches_path_painting() {
        for scale in [1., 1.5, 2.] {
            for alpha in [0, 83, 255] {
                let shape = Shape::rect((4., 4., 40., 40.));
                let clip = Shape::rect((10., 8., 24., 30.));
                for part in border_fills(&shape, [6., 4., 8., 6.], [[24, 92, 177, alpha]; 4]) {
                    let mut actual = Raster::new();
                    actual.begin(60., 60., scale);
                    actual.push_clip(&clip, Transform::identity());
                    let dev = actual.device(Transform::identity());
                    assert!(actual.fill_square_border(&part, dev));
                    let mut expected = Raster::new();
                    expected.begin(60., 60., scale);
                    let clip_path = rounded_rect(&clip).unwrap();
                    let mut mask = Mask::new(expected.width, expected.height).unwrap();
                    mask.fill_path(&clip_path, FillRule::Winding, true, dev);
                    let path = tiny_path(&part.region).unwrap();
                    expected.target.pixels().unwrap().fill_path(
                        &path,
                        &solid(part.color),
                        FillRule::EvenOdd,
                        dev,
                        Some(&mask),
                    );
                    assert_eq!(
                        actual.finish().unwrap().data(),
                        expected.finish().unwrap().data(),
                        "scale={scale} alpha={alpha}"
                    );
                }
            }
        }
    }

    #[test]
    fn square_border_under_viewport_clip_inside_lazy_shape_keeps_corners() {
        let mut actual = Raster::new();
        actual.begin(100., 100., 1.);
        // Prime first_clip_used so the rounded parent uses a lazy Shape clip.
        actual.push_clip(&Shape::rect((0., 0., 50., 50.)), Transform::identity());
        actual.pop_clip();
        let rounded = Shape::new((-4., -4., 108., 108.), [6.; 4]);
        let viewport = Shape::rect((0., 0., 100., 100.));
        actual.push_clip(&rounded, Transform::identity());
        actual.push_clip(&viewport, Transform::identity());
        let shape = Shape::rect((0., 0., 100., 100.));
        let part = border_fills(&shape, [2.; 4], [[20, 140, 220, 255]; 4]).remove(0);
        let dev = actual.device(Transform::identity());
        assert!(actual.fill_square_border(&part, dev));

        let mut expected = Raster::new();
        expected.begin(100., 100., 1.);
        let path = tiny_path(&part.region).unwrap();
        expected.target.pixels().unwrap().fill_path(
            &path,
            &solid(part.color),
            FillRule::EvenOdd,
            dev,
            None,
        );
        assert_eq!(
            actual.finish().unwrap().data(),
            expected.finish().unwrap().data(),
        );
    }

    #[test]
    fn solid_source_over_matches_masked_opaque_aa_edges_byte_for_byte() {
        let shape = Shape::new((4.3, 5.7, 38.4, 29.6), [9.5; 4]);
        let path = rounded_rect(&shape).unwrap();
        let mut full_mask = Mask::new(64, 64).unwrap();
        full_mask.data_mut().fill(255);
        for v in 0u8..=255 {
            let color = [v, 255 - v, v.wrapping_mul(3), 255];
            let mut masked = Pixmap::new(64, 64).unwrap();
            masked.fill(Color::from_rgba8(37, 119, 203, 255));
            masked.fill_path(
                &path,
                &solid(color),
                FillRule::Winding,
                Transform::identity(),
                Some(&full_mask),
            );
            let mut unmasked = Pixmap::new(64, 64).unwrap();
            unmasked.fill(Color::from_rgba8(37, 119, 203, 255));
            unmasked.fill_path(
                &path,
                &solid_source_over(color),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            assert_eq!(unmasked.data(), masked.data(), "color={color:?}");
        }
    }

    #[test]
    fn crossing_pure_rect_clip_fills_match_masked_paint_with_zero_mask_allocs() {
        let clip_shape = Shape::rect((10.0, 14.0, 44.0, 36.0));
        let cases = [
            Shape::new((14.3, 4.7, 36.4, 24.6), [9.5; 4]),
            Shape::new((14.3, 38.2, 36.4, 24.6), [9.5; 4]),
            Shape::new((2.5, 18.5, 22.0, 26.0), [8.0; 4]),
            Shape::new((42.5, 18.5, 22.0, 26.0), [8.0; 4]),
            Shape::new((2.0, 6.0, 60.0, 52.0), [12.0; 4]),
            Shape::rect((6.25, 10.75, 52.5, 42.5)),
            // Straight-body vertical crossings (top, bottom, both, corner-zone).
            Shape::new((14.0, -40.0, 36.0, 80.0), [8.0; 4]),
            Shape::new((14.0, 20.0, 36.0, 80.0), [8.0; 4]),
            Shape::new((14.0, -40.0, 36.0, 140.0), [8.0; 4]),
            Shape::new((14.0, -56.0, 36.0, 74.0), [8.0; 4]),
        ];
        for alpha in [255u8, 173] {
            let color = [38, 104, 216, alpha];
            for (ci, fill_shape) in cases.iter().enumerate() {
                let mut r = Raster::new();
                r.begin(64.0, 64.0, 2.0);
                for (i, p) in r
                    .target
                    .pixels()
                    .unwrap()
                    .pixels_mut()
                    .iter_mut()
                    .enumerate()
                {
                    *p = Color::from_rgba8((i * 19) as u8, (i * 43) as u8, (i * 71) as u8, 255)
                        .premultiply()
                        .to_color_u8();
                }
                let mut expected = r.target.pixels().unwrap().clone();
                let mut mask = Mask::new(128, 128).unwrap();
                mask.fill_path(
                    &rounded_rect(&clip_shape).unwrap(),
                    FillRule::Winding,
                    true,
                    Transform::from_scale(2.0, 2.0),
                );
                expected.fill_path(
                    &rounded_rect(fill_shape).unwrap(),
                    &solid(color),
                    FillRule::Winding,
                    Transform::from_scale(2.0, 2.0),
                    Some(&mask),
                );
                r.push_clip(&clip_shape, Transform::identity());
                r.fill(fill_shape, color, Transform::identity());
                r.pop_clip();
                assert_eq!(r.clip_allocations.get(), 0, "case={ci} alpha={alpha}");
                assert_eq!(
                    r.target.pixels().unwrap().data(),
                    expected.data(),
                    "case={ci} alpha={alpha}"
                );
            }
        }
    }

    #[test]
    fn fractional_curved_transformed_and_clipped_borders_keep_path_painting() {
        for case in 0..5 {
            let mut r = Raster::new();
            r.begin(60., 60., 1.);
            let mut shape = Shape::rect((4., 4., 40., 40.));
            let mut dev = Transform::identity();
            match case {
                0 => shape.rect.0 += 0.25,
                1 => shape.radii = [(4., 4.); 4],
                2 => dev = Transform::from_rotate(15.),
                3 => r.push_clip(&Shape::new((0., 0., 10., 10.), [3.; 4]), dev),
                _ => dev = Transform::from_scale(-1., 1.),
            }
            let part = border_fills(&shape, [2.; 4], [[10, 20, 30, 255]; 4]).remove(0);
            assert!(!r.fill_square_border(&part, dev));
        }
    }
}
