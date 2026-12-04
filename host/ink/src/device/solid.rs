//! Draw a large solid interior without running its edge coverage shader, and
//! exclude a large outer shadow's saturated border-box interior so the fragment
//! shader only runs over its four outer strips.
use crate::instance::{flags, Instance, Scissor};

/// Minimal pass hooks shared by wgpu and direct Metal for solid/shadow splitting.
pub(super) trait SolidPass {
    fn set_solid(&mut self, solid: bool);
    fn set_scissor(&mut self, scissor: Scissor);
    fn draw(&mut self, start: u32, end: u32);
}

fn clip1_radii(i: &Instance) -> [f32; 4] {
    [
        (i.clip_radii[2] & 0xffff) as f32 / 16.,
        (i.clip_radii[2] >> 16) as f32 / 16.,
        (i.clip_radii[3] & 0xffff) as f32 / 16.,
        (i.clip_radii[3] >> 16) as f32 / 16.,
    ]
}

fn shadow_interior(i: &Instance, scissor: Scissor) -> Option<Scissor> {
    if i.flags & flags::CLIP1 == 0
        || !i.param[0].is_finite()
        || (i.param[0] > 0. && i.param[0] < 1.0e-30)
        || !i.color.iter().all(|c| c.is_finite())
    {
        return None;
    }
    let [x, y, w, h] = i.clip1;
    let right = x + w;
    let bottom = y + h;
    if ![x, y, right, bottom].iter().all(|v| v.abs() < 32768.) {
        return None;
    }
    // `clip1` is in device pixels; inside its saturated region `1 - clip1` is 0,
    // so SrcOver shading produces transparent zero and can be skipped entirely.
    let radius = clip1_radii(i).into_iter().fold(0f32, f32::max);
    let margin = (radius + 1.).max(9.);
    let left = (x + margin).ceil().max(0.) as u32;
    let top = (y + margin).ceil().max(0.) as u32;
    let right = (right - margin).floor().max(0.) as u32;
    let bottom = (bottom - margin).floor().max(0.) as u32;
    let inner = scissor.intersect(Scissor {
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    });
    (inner.width >= 32 && inner.height >= 32).then_some(inner)
}

fn draw_rim<P: SolidPass>(pass: &mut P, s: Scissor, center: Scissor, index: u32) {
    let (right, bottom) = (s.x + s.width, s.y + s.height);
    let (inner_right, inner_bottom) = (center.x + center.width, center.y + center.height);
    for (l, t, r, b) in [
        (s.x, s.y, right, center.y),
        (s.x, inner_bottom, right, bottom),
        (s.x, center.y, center.x, inner_bottom),
        (inner_right, center.y, right, inner_bottom),
    ] {
        if l < r && t < b {
            pass.set_scissor(Scissor {
                x: l,
                y: t,
                width: r - l,
                height: b - t,
            });
            pass.draw(index, index + 1);
        }
    }
    pass.set_scissor(s);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// Sharp axis-aligned integer-pixel rect completely outside the batch scissor.
    Culled,
    /// Sharp axis-aligned integer-pixel rect: `vs_flat_fill` emits exact integer
    /// device vertices without fringe expansion, so consecutive `Flat` rects batch
    /// into one instanced draw under the batch scissor with no rim draws.
    Flat,
    /// Rounded or fractional-edge rect with a sizeable saturated interior:
    /// draw `solid` inside `center` and `edge` on the four rim strips.
    Interior(Scissor),
}

fn interior(i: &Instance, scissor: Scissor) -> Option<Plan> {
    let [sx, skew_y, skew_x, sy, tx, ty] = i.xform;
    let [x, y, w, h] = i.rect;
    // shape_coverage clamps pixel = 1 / scale up to 1e-5; above ~1e5 scale,
    // interior edges soften past one device pixel so stay on the edge shader.
    if skew_x != 0. || skew_y != 0. || !(sx > 0. && sy > 0. && sx < 99_999. && sy < 99_999.) {
        return None;
    }
    let right = x + w;
    let bottom = y + h;
    let d_left = sx * x + tx;
    let d_top = sy * y + ty;
    let d_right = sx * right + tx;
    let d_bottom = sy * bottom + ty;
    let edges = [
        x, y, right, bottom, tx, ty, d_left, d_top, d_right, d_bottom,
    ];
    if !edges.iter().all(|v| v.abs() < 32768.) || !i.radii.iter().all(|r| r.is_finite()) {
        return None;
    }
    // Sharp axis-aligned rects whose transformed device edges are exact integers
    // (invariant under FMA vs non-FMA) saturate every pixel inside and cover zero
    // pixels outside, so the fringe-free flat fill shader covers any size without
    // changing the scissor rect.
    if w > 0.
        && h > 0.
        && i.radii == [0.; 4]
        && d_left.fract() == 0.
        && d_top.fract() == 0.
        && d_right.fract() == 0.
        && d_bottom.fract() == 0.
        && sx.mul_add(x, tx) == d_left
        && sy.mul_add(y, ty) == d_top
        && sx.mul_add(right, tx) == d_right
        && sy.mul_add(bottom, ty) == d_bottom
    {
        let left = d_left.max(0.) as u32;
        let top = d_top.max(0.) as u32;
        let right = d_right.max(0.) as u32;
        let bottom = d_bottom.max(0.) as u32;
        let full = scissor.intersect(Scissor {
            x: left,
            y: top,
            width: right.saturating_sub(left),
            height: bottom.saturating_sub(top),
        });
        return Some(if full.width == 0 || full.height == 0 {
            Plan::Culled
        } else {
            Plan::Flat
        });
    }
    // Inside shape_coverage's saturated region, every pixel clears every corner
    // arc and saturates to full alpha. Round the scissor inward so no boundary
    // pixel changes.
    let radius = i.radii.into_iter().fold(0f32, f32::max);
    let margin = (radius + 1.).max(4. * (sx.recip() + sy.recip()) + 1.);
    let left = ((x + margin) * sx + tx).ceil().max(0.) as u32;
    let top = ((y + margin) * sy + ty).ceil().max(0.) as u32;
    let right = ((right - margin) * sx + tx).floor().max(0.) as u32;
    let bottom = ((bottom - margin) * sy + ty).floor().max(0.) as u32;
    let inner = scissor.intersect(Scissor {
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    });
    // Only split the instanced run to draw the interior and rim for sizeable fills.
    (inner.width >= 32 && inner.height >= 32).then_some(Plan::Interior(inner))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Edge,
    Flat,
}

/// Draw a run of unclipped solid `RoundedRect` instances. `active_is_solid` is
/// `Some(true)` if `solid` is already bound, `Some(false)` if `edge` is already
/// bound, or `None` if a different pipeline is currently bound. Returns the
/// resulting `active_is_solid` state. The scissor rect is always left at `s`.
pub(super) fn draw<P: SolidPass>(
    pass: &mut P,
    mut active_is_solid: Option<bool>,
    s: Scissor,
    start: u32,
    run: &[Instance],
) -> Option<bool> {
    let mut pending = start;
    let mut pending_mode = None::<Mode>;
    let flush = |pass: &mut P,
                 active_is_solid: &mut Option<bool>,
                 pending: &mut u32,
                 pending_mode: &mut Option<Mode>,
                 end: u32| {
        if let Some(mode) = pending_mode.take() {
            if *pending < end {
                let want_solid = mode == Mode::Flat;
                if *active_is_solid != Some(want_solid) {
                    pass.set_solid(want_solid);
                    *active_is_solid = Some(want_solid);
                }
                pass.draw(*pending, end);
            }
        }
        *pending = end;
    };

    for (index, instance) in (start..).zip(run) {
        match interior(instance, s) {
            None => {
                if pending_mode != Some(Mode::Edge) {
                    flush(
                        pass,
                        &mut active_is_solid,
                        &mut pending,
                        &mut pending_mode,
                        index,
                    );
                    pending_mode = Some(Mode::Edge);
                }
            }
            Some(Plan::Flat) => {
                if pending_mode != Some(Mode::Flat) {
                    flush(
                        pass,
                        &mut active_is_solid,
                        &mut pending,
                        &mut pending_mode,
                        index,
                    );
                    pending_mode = Some(Mode::Flat);
                }
            }
            Some(Plan::Culled) => {
                flush(
                    pass,
                    &mut active_is_solid,
                    &mut pending,
                    &mut pending_mode,
                    index,
                );
                pending = index + 1;
            }
            Some(Plan::Interior(center)) => {
                flush(
                    pass,
                    &mut active_is_solid,
                    &mut pending,
                    &mut pending_mode,
                    index,
                );
                pass.set_scissor(center);
                if active_is_solid != Some(true) {
                    pass.set_solid(true);
                }
                pass.draw(index, index + 1);
                pass.set_solid(false);
                active_is_solid = Some(false);
                draw_rim(pass, s, center, index);
                pending = index + 1;
            }
        }
    }
    let end = start + run.len() as u32;
    flush(
        pass,
        &mut active_is_solid,
        &mut pending,
        &mut pending_mode,
        end,
    );
    active_is_solid
}

pub(super) fn draw_shadow<P: SolidPass>(pass: &mut P, s: Scissor, start: u32, run: &[Instance]) {
    let mut pending = start;
    for (index, instance) in (start..).zip(run) {
        let Some(center) = shadow_interior(instance, s) else {
            continue;
        };
        if pending < index {
            pass.draw(pending, index);
        }
        draw_rim(pass, s, center, index);
        pending = index + 1;
    }
    let end = start + run.len() as u32;
    if pending < end {
        pass.draw(pending, end);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::device::{wgpu::Wgpu, Device};
    use crate::instance::{Bindings, Brush, Kind, RoundedClip};

    fn solid_interiors_frame() -> crate::Frame {
        let mut encoder = crate::Encoder::new(160, 120);
        encoder
            .push_clip(crate::instance::Clip::Scissor(Scissor {
                x: 3,
                y: 2,
                width: 150,
                height: 113,
            }))
            .unwrap();
        for (x, y, width, height, radii, transform, color, divided) in [
            (
                -8.,
                -8.,
                180.,
                145.,
                [0.; 4],
                [1., 0., 0., 1., 0., 0.],
                [0.4, 0.1, 0.2, 0.65],
                true,
            ),
            (
                8.,
                8.,
                60.,
                60.,
                [0.; 4],
                [1.5, 0., 0., 1.5, 0., 0.],
                [0.15, 0.45, 0.3, 0.8],
                true,
            ),
            (
                200.,
                200.,
                80.,
                80.,
                [0.; 4],
                [1., 0., 0., 1., 0., 0.],
                [0.8, 0.2, 0.1, 1.0],
                true,
            ),
            (
                1.25,
                2.625,
                122.,
                106.,
                [5., 9., 2., 12.],
                [1.1, 0., 0., 0.9, 0.2, -2.3],
                [0.1, 0.2, 0.3, 0.4],
                true,
            ),
            (
                0.,
                0.,
                110.,
                105.,
                [10.; 4],
                [1., 0.2, 0., 1., 1., 2.],
                [0.3, 0., 0., 0.4],
                false,
            ),
            (
                7.,
                10.,
                115.,
                99.,
                [3.; 4],
                [1., 0., 0., 1., 0., 0.],
                [0.2, 0.2, 0.2, 0.5],
                true,
            ),
            (
                4.,
                8.,
                20.,
                20.,
                [7.; 4],
                [1., 0., 0., 1., 0., 0.],
                [0.1, 0., 0.2, 0.3],
                false,
            ),
            (
                0.,
                0.,
                0.001,
                0.001,
                [0.; 4],
                [200_000., 0., 0., 200_000., 0., 0.],
                [0.6, 0.2, 0.4, 0.9],
                false,
            ),
        ] {
            let mut fill = Instance::rounded([x, y, width, height], radii, color);
            fill.xform = transform;
            assert_eq!(interior(&fill, encoder.scissor()).is_some(), divided);
            encoder.push(fill, Bindings::default()).unwrap();
        }
        encoder.finish()
    }

    fn shadow_interiors_frame() -> crate::Frame {
        let mut encoder = crate::Encoder::new(180, 140);
        encoder
            .push_clip(crate::instance::Clip::Scissor(Scissor {
                x: 4,
                y: 3,
                width: 170,
                height: 132,
            }))
            .unwrap();
        for (box_rect, radii, sigma, divided) in [
            ([24.25, 20.5, 118., 86.], [12., 4., 10., 8.], 6.0f32, true),
            ([16., 18., 130., 94.], [0.; 4], 4.0f32, true),
            ([20., 22., 30., 30.], [6.; 4], 5.0f32, false),
        ] {
            let pad = (3. * sigma + 4.).ceil();
            let mut s = Instance::new(
                Kind::Shadow,
                Brush::Solid,
                [
                    box_rect[0] - pad,
                    box_rect[1] - pad,
                    box_rect[2] + 2. * pad,
                    box_rect[3] + 2. * pad,
                ],
            );
            s.uv = box_rect;
            s.radii = radii;
            s.param = [sigma, 0., 0., 0.];
            s.color = [0., 0., 0., 0.35];
            s.set_clip(
                1,
                RoundedClip {
                    rect: box_rect,
                    radii,
                },
            )
            .unwrap();
            assert_eq!(shadow_interior(&s, encoder.scissor()).is_some(), divided);
            encoder.push(s, Bindings::default()).unwrap();
        }
        encoder.finish()
    }

    #[test]
    fn solid_interiors_match_the_edge_shader_on_the_whole_frame() {
        let mut device = Wgpu::new().unwrap();
        let target = device.create_target(160, 120).unwrap();
        let frame = solid_interiors_frame();
        device.general_only = true;
        device
            .render(&frame, target, Some([0.02, 0.1, 0.15, 0.25]))
            .unwrap();
        let expected = device.readback(target).unwrap();
        device.general_only = false;
        device
            .render(&frame, target, Some([0.02, 0.1, 0.15, 0.25]))
            .unwrap();
        assert_eq!(device.readback(target).unwrap(), expected);
    }

    #[test]
    fn shadow_interiors_match_the_general_program_pixel_for_pixel() {
        let mut device = Wgpu::new().unwrap();
        let target = device.create_target(180, 140).unwrap();
        let frame = shadow_interiors_frame();
        device.general_only = true;
        device
            .render(&frame, target, Some([0.9, 0.9, 0.9, 1.0]))
            .unwrap();
        let expected = device.readback(target).unwrap();
        device.general_only = false;
        device
            .render(&frame, target, Some([0.9, 0.9, 0.9, 1.0]))
            .unwrap();
        assert_eq!(device.readback(target).unwrap(), expected);
    }

    #[cfg(exact_ink_metal)]
    #[test]
    fn metal_specialized_programs_match_the_general_program_pixel_for_pixel() {
        use crate::device::{metal::Metal, Format, TextureDesc};

        let mut device = Metal::new().unwrap();
        let target = device.create_target(160, 120).unwrap();
        let frame = solid_interiors_frame();
        device.general_only = true;
        device
            .render(&frame, target, Some([0.02, 0.1, 0.15, 0.25]))
            .unwrap();
        let expected = device.readback(target).unwrap();
        device.general_only = false;
        device
            .render(&frame, target, Some([0.02, 0.1, 0.15, 0.25]))
            .unwrap();
        assert_eq!(device.readback(target).unwrap(), expected);

        let shadow_target = device.create_target(180, 140).unwrap();
        let shadow_frame = shadow_interiors_frame();
        device.general_only = true;
        device
            .render(&shadow_frame, shadow_target, Some([0.9, 0.9, 0.9, 1.0]))
            .unwrap();
        let expected_shadow = device.readback(shadow_target).unwrap();
        device.general_only = false;
        device
            .render(&shadow_frame, shadow_target, Some([0.9, 0.9, 0.9, 1.0]))
            .unwrap();
        assert_eq!(device.readback(shadow_target).unwrap(), expected_shadow);

        // Verify glyph + mixed general/solid/glyph state transitions pixel-for-pixel.
        let glyph_tex = device
            .create_texture(TextureDesc {
                width: 8,
                height: 8,
                format: Format::Alpha,
                mipmapped: false,
            })
            .unwrap();
        let glyph_data: Vec<u8> = (0..64u8).map(|i| i.wrapping_mul(4)).collect();
        device
            .upload_texture(glyph_tex, [0, 0], [8, 8], &glyph_data)
            .unwrap();
        let img_tex = device.create_texture(TextureDesc::rgba(4, 4)).unwrap();
        device
            .upload_texture(img_tex, [0, 0], [4, 4], &[30, 80, 140, 200].repeat(16))
            .unwrap();
        let mut enc = crate::Encoder::new(160, 120);
        enc.push(
            Instance::rounded([0., 0., 160., 120.], [0.; 4], [0.9, 0.92, 0.95, 1.0]),
            Bindings::default(),
        )
        .unwrap();
        enc.push(
            Instance::rounded(
                [10.5, 12.25, 80., 40.],
                [8., 4., 10., 6.],
                [0.2, 0.4, 0.8, 0.9],
            ),
            Bindings::default(),
        )
        .unwrap();
        let mut g = Instance::new(Kind::Glyph, Brush::Solid, [18.5, 22.0, 24.0, 24.0]);
        g.uv = [0., 0., 1., 1.];
        g.color = [0.1, 0.15, 0.2, 0.85];
        enc.push(
            g,
            Bindings {
                glyph: glyph_tex,
                ..Default::default()
            },
        )
        .unwrap();
        let mut img = Instance::new(Kind::RoundedRect, Brush::Image, [100., 20., 40., 40.]);
        img.radii = [6.; 4];
        img.uv = [0., 0., 1., 1.];
        enc.push(
            img,
            Bindings {
                image: img_tex,
                ..Default::default()
            },
        )
        .unwrap();
        let mut g2 = Instance::new(Kind::Glyph, Brush::Solid, [60., 70., 20., 20.]);
        g2.uv = [0.25, 0.25, 0.5, 0.5];
        g2.color = [0.8, 0.1, 0.2, 1.0];
        enc.push(
            g2,
            Bindings {
                glyph: glyph_tex,
                ..Default::default()
            },
        )
        .unwrap();
        let mixed = enc.finish();
        device.general_only = true;
        device.render(&mixed, target, Some([0.; 4])).unwrap();
        let expected_mixed = device.readback(target).unwrap();
        device.general_only = false;
        device.render(&mixed, target, Some([0.; 4])).unwrap();
        assert_eq!(device.readback(target).unwrap(), expected_mixed);
    }
}
