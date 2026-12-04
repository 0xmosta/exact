//! Large rounded panels have a rectangular interior with full coverage. Blend
//! that interior with SIMD; let tiny-skia rasterize the curved end strips.
use super::*;

impl Raster {
    #[cfg(test)]
    pub(super) fn fill_solid_middle(
        &mut self,
        shape: &Shape,
        color: [u8; 4],
        path: &Path,
        dev: Transform,
    ) -> bool {
        if self.has_active_clip() {
            return false;
        }
        self.fill_solid_interior(shape, color, path, dev, false)
    }

    pub(super) fn fill_solid_interior(
        &mut self,
        shape: &Shape,
        color: [u8; 4],
        path: &Path,
        dev: Transform,
        inside_rect_clip: bool,
    ) -> bool {
        if shape.corners.is_some()
            || !dev.is_finite()
            || dev.kx != 0.
            || dev.ky != 0.
            || dev.sx <= 0.
            || dev.sy <= 0.
            || self.width > 8191
            || self.height > 8191
        {
            return false;
        }
        let Some(core) = self.active_clip_core() else {
            return false;
        };
        let (x, y, w, h) = shape.rect;
        if ![x, y, w, h].iter().all(|v| v.is_finite()) {
            return false;
        }
        let left = x * dev.sx + dev.tx;
        let right = (x + w) * dev.sx + dev.tx;
        let top = y * dev.sy + dev.ty;
        let bottom = (y + h) * dev.sy + dev.ty;
        if ![left, right, top, bottom]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 8191.)
        {
            return false;
        }
        let clipped_box = |l: f32, t: f32, r: f32, b: f32| -> Option<[usize; 4]> {
            let rect = core.intersect_rect(
                l.max(0.0),
                t.max(0.0),
                r.min(self.width as f32),
                b.min(self.height as f32),
            )?;
            Some([
                rect.left() as usize,
                rect.top() as usize,
                rect.right() as usize,
                rect.bottom() as usize,
            ])
        };
        if !shape.rounded() {
            let unclipped = !self.has_active_clip();
            let int_x = left.fract() == 0.0 && right.fract() == 0.0;
            let int_y = top.fract() == 0.0 && bottom.fract() == 0.0;
            // Exact integer rect unclipped or under a pure rectangular clip:
            // every pixel has full coverage, so skip tiny-skia completely.
            if int_x && int_y && (unclipped || self.pure_rect_clip().is_some()) {
                let Some([cl, ct, cr, cb]) = clipped_box(left, top, right, bottom) else {
                    return true;
                };
                self.fill_solid_block(cl, ct, cr, cb, color);
                return true;
            }
            let ix0 = if left.fract() == 0.0 {
                left
            } else {
                left.ceil() + 1.0
            };
            let ix1 = if right.fract() == 0.0 {
                right
            } else {
                right.floor() - 1.0
            };
            let iy0 = if top.fract() == 0.0 {
                top
            } else {
                top.ceil() + 1.0
            };
            let iy1 = if bottom.fract() == 0.0 {
                bottom
            } else {
                bottom.floor() - 1.0
            };
            let Some([cl, ct, cr, cb]) = clipped_box(ix0, iy0, ix1, iy1) else {
                return false;
            };
            let area = (cr - cl) * (cb - ct);
            if area < 512 || (cr - cl) < 16 || (cb - ct) < 4 {
                return false;
            }
            // Unclipped axis-aligned rect with exact integer left/right edges
            // and fractional top/bottom: fill interior directly and rasterize
            // only the 1-2px fractional top/bottom strips.
            if unclipped && int_x {
                self.fill_solid_block(cl, ct, cr, cb, color);
                let paint = solid(color);
                if top < ct as f32 && ct > 0 {
                    if let Some(strip) = Rect::from_ltrb(left, top, right, ct as f32) {
                        let strip_path = PathBuilder::from_rect(strip);
                        if let Some(t) = self
                            .target
                            .bounded_pixels(strip_path.bounds(), Transform::identity())
                        {
                            t.fill_path(
                                &strip_path,
                                &paint,
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
                if (cb as f32) < bottom && cb < self.height as usize {
                    if let Some(strip) = Rect::from_ltrb(left, cb as f32, right, bottom) {
                        let strip_path = PathBuilder::from_rect(strip);
                        if let Some(t) = self
                            .target
                            .bounded_pixels(strip_path.bounds(), Transform::identity())
                        {
                            t.fill_path(
                                &strip_path,
                                &paint,
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
                return true;
            }
            return self.fill_path_with_hole(path, dev, color, [cl, ct, cr, cb], inside_rect_clip);
        }
        if !shape.radii.iter().all(|&(rx, ry)| {
            rx.is_finite() && ry.is_finite() && rx >= 0. && ry >= 0. && rx <= w / 2. && ry <= h / 2.
        }) {
            return false;
        }
        let [tl, tr, br, bl] = shape.radii;
        // Stay away from curve endpoints and their antialiasing footprint.
        let vert = clipped_box(
            if left.fract() == 0.0 {
                left
            } else {
                left.ceil() + 2.0
            },
            (top + tl.1.max(tr.1) * dev.sy + 2.0).ceil(),
            if right.fract() == 0.0 {
                right
            } else {
                right.floor() - 2.0
            },
            (bottom - bl.1.max(br.1) * dev.sy - 2.0).floor(),
        );
        let horiz = clipped_box(
            (left + tl.0.max(bl.0) * dev.sx + 2.0).ceil(),
            if top.fract() == 0.0 {
                top
            } else {
                top.ceil() + 2.0
            },
            (right - tr.0.max(br.0) * dev.sx - 2.0).floor(),
            if bottom.fract() == 0.0 {
                bottom
            } else {
                bottom.floor() - 2.0
            },
        );
        let best = match (vert, horiz) {
            (Some(a), Some(b)) => {
                if (a[2] - a[0]) * (a[3] - a[1]) >= (b[2] - b[0]) * (b[3] - b[1]) {
                    a
                } else {
                    b
                }
            }
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return false,
        };
        let (cw, ch) = (best[2] - best[0], best[3] - best[1]);
        if cw < 16 || ch < 4 || cw * ch < 1024 {
            return false;
        }
        self.fill_path_with_hole(path, dev, color, best, inside_rect_clip)
    }

    pub(super) fn fill_solid_block(
        &mut self,
        left: usize,
        top: usize,
        right: usize,
        bottom: usize,
        color: [u8; 4],
    ) {
        if color[3] == 255 {
            let pixel = Color::from_rgba8(color[0], color[1], color[2], 255)
                .premultiply()
                .to_color_u8();
            self.target.draw_rows(|target| {
                let width = target.width() as usize;
                for row in target.pixels_mut()[top * width..bottom * width].chunks_exact_mut(width)
                {
                    row[left..right].fill(pixel);
                }
                top as u32..bottom as u32
            });
        } else {
            let c = Color::from_rgba8(color[0], color[1], color[2], color[3]).premultiply();
            let rgba = [c.red(), c.green(), c.blue(), c.alpha()].map(|v| (v * 255. + 0.5) as u16);
            self.target.draw_rows(|target| {
                let stride = target.width() as usize * 4;
                for row in target.data_mut()[top * stride..bottom * stride].chunks_exact_mut(stride)
                {
                    blend(&mut row[left * 4..right * 4], rgba);
                }
                top as u32..bottom as u32
            });
        }
    }

    fn fill_path_with_hole(
        &mut self,
        path: &Path,
        dev: Transform,
        color: [u8; 4],
        [left, top, right, bottom]: [usize; 4],
        inside_rect_clip: bool,
    ) -> bool {
        let Some(path) = path.clone().transform(dev) else {
            return false;
        };
        // Cancel the integer interior with an opposite-winding contour. Keep
        // every original curve coordinate unchanged, including its AA rounding.
        let mut edges = PathBuilder::new();
        edges.push_path(&path);
        edges.move_to(left as f32, top as f32);
        edges.line_to(left as f32, bottom as f32);
        edges.line_to(right as f32, bottom as f32);
        edges.line_to(right as f32, top as f32);
        edges.close();
        let Some(edges) = edges.finish() else {
            return false;
        };
        if self.has_active_clip()
            && !inside_rect_clip
            && self.fill_path_under_pure_rect_clip(&edges, Transform::identity(), color)
        {
            self.fill_solid_block(left, top, right, bottom, color);
            return true;
        }
        // Keep tiny-skia on lowp `SourceOver` (not `Source`) for opaque AA
        // edges inside an active clip without materializing a lazy clip mask.
        let clip_source_over = self.has_active_clip() && inside_rect_clip && color[3] == 255;
        let edges_mask = if !self.has_active_clip() || inside_rect_clip {
            None
        } else {
            self.active_clip().cloned()
        };
        let edges_paint = if clip_source_over {
            solid_source_over(color)
        } else {
            solid(color)
        };
        let dirty_bounds = if let Some(&(cx, cy, cw, ch)) = self.text_clips.last() {
            let pb = path.bounds();
            Rect::from_ltrb(
                pb.left().max(cx),
                pb.top().max(cy),
                pb.right().min(cx + cw),
                pb.bottom().min(cy + ch),
            )
            .unwrap_or(pb)
        } else {
            path.bounds()
        };
        let Some(target) = self
            .target
            .bounded_pixels(dirty_bounds, Transform::identity())
        else {
            return false;
        };
        target.fill_path(
            &edges,
            &edges_paint,
            FillRule::Winding,
            Transform::identity(),
            edges_mask.as_deref(),
        );
        if color[3] == 255 {
            let pixel = Color::from_rgba8(color[0], color[1], color[2], 255)
                .premultiply()
                .to_color_u8();
            let width = self.width as usize;
            for row in target.pixels_mut()[top * width..bottom * width].chunks_exact_mut(width) {
                row[left..right].fill(pixel);
            }
        } else {
            let c = Color::from_rgba8(color[0], color[1], color[2], color[3]).premultiply();
            let rgba = [c.red(), c.green(), c.blue(), c.alpha()].map(|v| (v * 255. + 0.5) as u16);
            let stride = self.width as usize * 4;
            for row in target.data_mut()[top * stride..bottom * stride].chunks_exact_mut(stride) {
                blend(&mut row[left * 4..right * 4], rgba);
            }
        }
        true
    }
}

pub(super) fn blend(bytes: &mut [u8], rgba: [u16; 4]) {
    let inverse = 255 - rgba[3];
    if inverse == 0 {
        let pixel = [rgba[0] as u8, rgba[1] as u8, rgba[2] as u8, rgba[3] as u8];
        for dst in bytes.as_chunks_mut::<4>().0 {
            *dst = pixel;
        }
        return;
    }
    #[cfg(target_arch = "x86_64")]
    let offset = {
        use std::arch::x86_64::*;
        let mut offset = 0;
        // SSE2 is baseline on x86-64. Unaligned loads/stores stay within each
        // complete 16-byte chunk; all products and sums fit in unsigned u16.
        #[allow(unsafe_code)]
        unsafe {
            let zero = _mm_setzero_si128();
            let inv = _mm_set1_epi16(inverse as i16);
            let rounding = _mm_set1_epi16(255);
            let src = _mm_setr_epi16(
                rgba[0] as i16,
                rgba[1] as i16,
                rgba[2] as i16,
                rgba[3] as i16,
                rgba[0] as i16,
                rgba[1] as i16,
                rgba[2] as i16,
                rgba[3] as i16,
            );
            while offset + 16 <= bytes.len() {
                let address = bytes.as_mut_ptr().add(offset).cast::<__m128i>();
                let dst = _mm_loadu_si128(address);
                let lo = _mm_unpacklo_epi8(dst, zero);
                let hi = _mm_unpackhi_epi8(dst, zero);
                let over = |v| {
                    _mm_add_epi16(
                        src,
                        _mm_srli_epi16::<8>(_mm_add_epi16(_mm_mullo_epi16(v, inv), rounding)),
                    )
                };
                _mm_storeu_si128(address, _mm_packus_epi16(over(lo), over(hi)));
                offset += 16;
            }
        }
        offset
    };
    #[cfg(target_arch = "aarch64")]
    let offset = if has_neon() {
        // SAFETY: `has_neon()` verified NEON support; chunk loop bounds every 16-byte load/store.
        #[allow(unsafe_code)]
        unsafe {
            blend_row_neon(bytes, rgba, inverse)
        }
    } else {
        0
    };
    for pixel in bytes[offset..].as_chunks_mut::<4>().0 {
        for i in 0..4 {
            // tiny-skia lowp source-over uses ceil(product / 256), not / 255.
            pixel[i] = (rgba[i] + ((pixel[i] as u16 * inverse + 255) >> 8)) as u8;
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn has_neon() -> bool {
    #[cfg(target_vendor = "apple")]
    {
        true
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        std::arch::is_aarch64_feature_detected!("neon")
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_code)]
unsafe fn blend_row_neon(bytes: &mut [u8], rgba: [u16; 4], inverse: u16) -> usize {
    use std::arch::aarch64::*;
    let mut offset = 0;
    let inv = vdup_n_u8(inverse as u8);
    let rounding = vdupq_n_u16(255);
    let src_lanes = [
        rgba[0], rgba[1], rgba[2], rgba[3], rgba[0], rgba[1], rgba[2], rgba[3],
    ];
    let src = vld1q_u16(src_lanes.as_ptr());
    while offset + 16 <= bytes.len() {
        let ptr = bytes.as_mut_ptr().add(offset);
        let dst = vld1q_u8(ptr);
        let lo = vmlal_u8(rounding, vget_low_u8(dst), inv);
        let hi = vmlal_u8(rounding, vget_high_u8(dst), inv);
        let lo = vaddq_u16(src, vshrq_n_u16::<8>(lo));
        let hi = vaddq_u16(src, vshrq_n_u16::<8>(hi));
        vst1q_u8(ptr, vcombine_u8(vqmovn_u16(lo), vqmovn_u16(hi)));
        offset += 16;
    }
    offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_panel_matches_reference_and_refusals_do_not_write() {
        let mut r = Raster::new();
        r.begin(5120., 1440., 1.);
        let mut shape = Shape::rect((16., 16., 5088., 161.));
        shape.radii = [(8., 8.); 4];
        let color = [20, 25, 29, 232];
        let mut expected = r.target.pixels().unwrap().clone();
        expected.fill_path(
            &rounded_rect(&shape).unwrap(),
            &solid(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        r.fill(&shape, color, Transform::identity());
        assert!(r.target.pixels().unwrap().data() == expected.data());

        for case in 0..6 {
            let mut r = Raster::new();
            r.begin(420., 200., 1.);
            let mut shape = Shape::rect((4., 16., 408., 120.));
            shape.radii = [(8., 8.); 4];
            let mut dev = Transform::identity();
            match case {
                0 => r.push_clip(&Shape::rect((8., 8., 200., 100.)), dev),
                1 => dev = Transform::from_rotate(5.),
                2 => dev = Transform::from_scale(-1., 1.),
                3 => shape.radii[0].1 = 80.,
                4 => shape.rect.2 = 12.,
                5 => shape.rect.1 = 300.,
                _ => unreachable!(),
            }
            let previous = r.target.pixels().unwrap().data().to_vec();
            let path = rounded_rect(&shape).unwrap();
            assert!(
                !r.fill_solid_middle(&shape, color, &path, dev),
                "case={case}"
            );
            assert!(r.target.pixels().unwrap().data() == previous);
        }
    }

    #[test]
    fn blend_matches_tiny_skia_with_unaligned_tails_and_all_alpha_values() {
        for alpha in 0..=255 {
            let color = [219, 71, 253, alpha];
            let c = Color::from_rgba8(color[0], color[1], color[2], alpha).premultiply();
            let rgba = [c.red(), c.green(), c.blue(), c.alpha()].map(|v| (v * 255. + 0.5) as u16);
            for count in [1, 3, 4, 5, 17, 31] {
                let mut reference = Pixmap::new(count, 1).unwrap();
                for (i, pixel) in reference.pixels_mut().iter_mut().enumerate() {
                    *pixel = Color::from_rgba8(11, 252, 139, (i * 31) as u8)
                        .premultiply()
                        .to_color_u8();
                }
                let mut actual = vec![193; reference.data().len() + 6];
                actual[3..3 + reference.data().len()].copy_from_slice(reference.data());
                blend(&mut actual[3..3 + reference.data().len()], rgba);
                reference.fill_path(
                    &PathBuilder::from_rect(Rect::from_xywh(0., 0., count as f32, 1.).unwrap()),
                    &solid(color),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
                assert_eq!(&actual[3..3 + reference.data().len()], reference.data());
                assert_eq!(&actual[..3], &[193; 3]);
                assert_eq!(&actual[actual.len() - 3..], &[193; 3]);
            }
        }
    }

    #[test]
    fn rounded_middle_matches_reference_over_translucent_pixels() {
        for scale in [1., 1.25, 1.5, 2.] {
            for y in [-12.25, 0., 16., 17.75123, 110.] {
                for alpha in [0, 1, 83, 127, 232, 254, 255] {
                    let mut r = Raster::new();
                    r.begin(420., 200., scale);
                    let target = r.target.pixels().unwrap();
                    for (i, p) in target.pixels_mut().iter_mut().enumerate() {
                        *p = Color::from_rgba8(
                            (i * 17) as u8,
                            (i * 41) as u8,
                            (i * 7) as u8,
                            (i * 3) as u8,
                        )
                        .premultiply()
                        .to_color_u8();
                    }
                    let mut expected = target.clone();
                    let mut shape = Shape::rect((4., y, 408., 120.));
                    shape.radii = [(8., 9.), (17., 13.), (12., 19.), (6., 7.)];
                    let path = rounded_rect(&shape).unwrap();
                    let color = [20, 25, 29, alpha];
                    let dev = r.device(Transform::identity());
                    expected.fill_path(&path, &solid(color), FillRule::Winding, dev, None);
                    assert!(r.fill_solid_middle(&shape, color, &path, dev));
                    assert!(
                        r.target.pixels().unwrap().data() == expected.data(),
                        "scale={scale} y={y} alpha={alpha}"
                    );
                }
            }
        }
    }

    #[test]
    fn fill_solid_interior_matches_reference_across_shapes_fractions_and_clips() {
        let clips: [Option<Shape>; 4] = [
            None,
            Some(Shape::rect((8., 12., 180., 96.))),
            Some(Shape::rect((7.25, 11.75, 181.5, 95.25))),
            Some(Shape::new((6.5, 10.25, 184., 98.5), [10.; 4])),
        ];
        let shapes = [
            Shape::rect((0., 0., 200., 120.)),
            Shape::rect((0., 14.375, 200., 80.25)),
            Shape::rect((12.25, 16.5, 140.5, 76.75)),
            Shape::new((14.25, 20.5, 150., 70.), [12.; 4]),
            Shape::new((10., 8., 170., 36.), [8.; 4]),
            Shape::new((140., 40., 80., 90.), [10.; 4]),
        ];
        for scale in [1., 1.25, 2.] {
            for (ci, clip) in clips.iter().enumerate() {
                for (si, shape) in shapes.iter().enumerate() {
                    for alpha in [120, 255] {
                        let mut r = Raster::new();
                        r.begin(200., 120., scale);
                        let target = r.target.pixels().unwrap();
                        for (i, p) in target.pixels_mut().iter_mut().enumerate() {
                            *p = Color::from_rgba8(
                                (i * 19) as u8,
                                (i * 37) as u8,
                                (i * 53) as u8,
                                (i * 13) as u8,
                            )
                            .premultiply()
                            .to_color_u8();
                        }
                        let mut expected = target.clone();
                        let dev = r.device(Transform::identity());
                        let expected_mask = clip.as_ref().map(|c| {
                            let mut m = Mask::new(r.width, r.height).unwrap();
                            m.fill_path(&rounded_rect(c).unwrap(), FillRule::Winding, true, dev);
                            m
                        });
                        if let Some(c) = clip {
                            r.push_clip(c, Transform::identity());
                        }
                        let color = [38, 104, 216, alpha];
                        r.fill(shape, color, Transform::identity());
                        expected.fill_path(
                            &rounded_rect(shape).unwrap(),
                            &solid(color),
                            FillRule::Winding,
                            dev,
                            expected_mask.as_ref(),
                        );
                        assert!(
                            r.target.pixels().unwrap().data() == expected.data(),
                            "scale={scale} clip={ci} shape={si} alpha={alpha}"
                        );
                    }
                }
            }
        }
    }
}
