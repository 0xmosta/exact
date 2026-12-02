use super::*;
use crate::{gpu::Gpu, raster::Raster};

fn scene(b: &mut dyn Backend, origin: (f32, f32), picture: bool) {
    let ts = Transform::from_translate(origin.0, origin.1);
    b.push_clip(&Shape::new((-6., -5., 58., 49.), [11.; 4]), ts);
    b.push_opacity(0.72);
    b.fill(
        &Shape::elliptical((-4., -3., 54., 45.), [(17., 9.); 4]),
        [40, 170, 230, 255],
        ts,
    );
    b.push_clip(&Shape::new((4., 2., 39., 34.), [9.; 4]), ts);
    b.slot_begin(7);
    if picture {
        slot(b, ts);
    }
    b.slot_end();
    b.fill(&Shape::rect((20., 21., 20., 10.)), [220, 30, 80, 190], ts);
    b.pop_clip();
    b.pop_opacity();
    b.pop_clip();
}

fn slot(b: &mut dyn Backend, ts: Transform) {
    let mut pixels = Pixmap::new(2, 2).unwrap();
    pixels.fill(tiny_skia::Color::from_rgba8(220, 200, 15, 255));
    b.canvas(&Arc::new(pixels), (-10., -10., 80., 80.), &[], ts);
}

fn outer(b: &mut dyn Backend, n: usize) {
    b.push_clip(
        &Shape::rect((12. + n as f32 * 7., 8., 58., 60.)),
        Transform::identity(),
    );
    for offset in [0., 3.] {
        b.push_clip(
            &Shape::new((9. + offset, 7. + offset, 65., 65.), [13.; 4]),
            Transform::identity(),
        );
    }
}

#[test]
fn retained_coverage_matches_a_fresh_walk_at_the_viewport_origin() {
    let Some(mut ink) = crate::test_device(Ink::new()) else {
        return;
    };
    let mut differences = Vec::new();
    for scale in [1., 2.] {
        for origin in [
            (0., 0.),
            (-1., -1.),
            (-0.25, -0.75),
            (0.25, -0.25),
            (13., 9.),
        ] {
            for picture in [false, true] {
                for recorded in [origin, (origin.0 + 13., origin.1 + 9.)] {
                    ink.begin(90., 85., scale);
                    ink.row_begin(1, recorded, None);
                    scene(&mut ink, recorded, picture);
                    ink.row_end((-6., -5., 58., 49.));
                    ink.begin(90., 85., scale);
                    assert!(ink.reusable(1, origin));
                    ink.row_draw(1, origin, (origin.0 - 6., origin.1 - 5., 58., 49.));
                    let kept = ink.finish().unwrap();
                    if origin == (13., 9.) {
                        assert_eq!(ink.paths.stats().misses, 0, "visible coverage is reused");
                    }
                    ink.begin(90., 85., scale);
                    scene(&mut ink, origin, picture);
                    let fresh = ink.finish().unwrap();
                    let maximum = kept
                        .data()
                        .iter()
                        .zip(fresh.data())
                        .map(|(a, b)| a.abs_diff(*b))
                        .max()
                        .unwrap();
                    if maximum > 1 {
                        differences.push((scale, recorded, origin, picture, maximum));
                    }
                    ink.row_free(1);
                }
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{}: retained/fresh maximum channel errors: {differences:?}",
        ink.info().api
    );
}

#[test]
fn kept_rows_move_reclip_and_replace_a_slot_without_recording_the_row() {
    let ink = crate::test_device(Ink::new()).map(|ink| Box::new(ink) as Box<dyn Backend>);
    let gpu = crate::test_device(Gpu::new()).map(|gpu| Box::new(gpu) as Box<dyn Backend>);
    for mut b in ink.into_iter().chain(gpu) {
        for scale in [1., 2.] {
            b.begin(90., 85., scale);
            outer(b.as_mut(), 0);
            b.row_begin(1, (13., 9.), None);
            scene(b.as_mut(), (13., 9.), false);
            assert_eq!(b.row_end((-6., -5., 58., 49.)), 1);
            for _ in 0..3 {
                b.pop_clip();
            }
            for (n, origin) in [(0, (23., 25.)), (1, (9., 11.)), (2, (28., 31.))] {
                b.begin(90., 85., scale);
                outer(b.as_mut(), n);
                if n == 2 {
                    assert!(b.slot_again(1, 7));
                    slot(b.as_mut(), Transform::from_translate(13., 9.));
                    b.slot_end();
                }
                assert!(b.row_culled((200., 0., 20., 20.)));
                assert!(!b.row_culled((20., 20., 20., 20.)));
                b.row_draw(1, origin, (origin.0 - 6., origin.1 - 5., 58., 49.));
                for _ in 0..3 {
                    b.pop_clip();
                }
                let actual = b.finish().unwrap();
                let mut cpu = Raster::new();
                cpu.begin(90., 85., scale);
                outer(&mut cpu, n);
                scene(&mut cpu, origin, n == 2);
                for _ in 0..3 {
                    cpu.pop_clip();
                }
                let expected = cpu.finish().unwrap();
                let mean = actual
                    .data()
                    .iter()
                    .zip(expected.data())
                    .map(|(a, b)| a.abs_diff(*b) as f64)
                    .sum::<f64>()
                    / actual.data().len() as f64;
                assert!(
                    mean < 3.,
                    "{} scale {scale} step {n}: mean {mean}",
                    b.name()
                );
            }
            b.row_free(1);
            assert!(!b.slot_again(1, 7));
        }
    }
}

#[test]
fn failed_recordings_are_not_kept_and_the_next_row_is_complete() {
    let Some(mut ink) = crate::test_device(Ink::new()) else {
        return;
    };
    let ts = Transform::identity();
    let Some(mut fresh) = crate::test_device(Ink::new()) else {
        return;
    };
    fresh.begin(90., 85., 1.);
    fresh.row_begin(1, (0., 0.), None);
    scene(&mut fresh, (0., 0.), true);
    fresh.row_end((0., 0., 90., 85.));
    fresh.row_draw(1, (0., 0.), (0., 0., 90., 85.));
    let expected = fresh.finish().unwrap();
    for failure in 0..4 {
        let image = Arc::new(Pixmap::new(2, 2).unwrap());
        ink.begin(90., 85., 1.);
        ink.row_begin(1, (0., 0.), None);
        scene(&mut ink, (0., 0.), true);
        ink.slot_begin(17);
        ink.fill(
            &Shape::elliptical((1., 2., 30., 20.), [(6., 4.); 4]),
            [100, 150, 200, 255],
            ts,
        );
        ink.canvas(&image, (0., 0., 2., 2.), &[], ts);
        ink.slot_end();
        assert!(ink.paths.stats().pinned_textures > 0);
        if failure == 1 {
            ink.slot_begin(8);
        }
        if failure == 2 {
            assert!(ink.layer_begin(9, ts, (0., 0.), (0., 0.), [0., 0., 1., 0., 1., 0., 0., 1.]));
        }
        if failure == 3 {
            ink.row_end((0., 0., 90., 85.));
            ink.row_draw(1, (0., 0.), (0., 0., 90., 85.));
            ink.finish().unwrap();
            ink.begin(90., 85., 1.);
            assert!(ink.slot_again(1, 17));
        }
        ink.error = Some("injected recording failure".into());
        ink.fill(&Shape::rect((0., 0., 90., 85.)), [200, 0, 0, 255], ts);
        if failure == 1 || failure == 3 {
            ink.slot_end();
        }
        if failure == 2 {
            ink.layer_end();
        }
        if failure != 3 {
            ink.row_end((0., 0., 90., 85.));
        }
        assert!(
            !ink.rows.kept.contains_key(&1),
            "failed recording was published"
        );
        assert_eq!(ink.paths.stats().pinned_textures, 0);
        assert!(ink.finish().is_err());
        let released = Arc::downgrade(&image);
        drop(image);
        ink.begin(90., 85., 1.);
        assert!(
            released.upgrade().is_none(),
            "failed row kept its image pinned"
        );
        ink.row_begin(2, (0., 0.), None);
        scene(&mut ink, (0., 0.), true);
        ink.row_end((0., 0., 90., 85.));
        ink.row_draw(2, (0., 0.), (0., 0., 90., 85.));
        let actual = ink.finish().unwrap();
        ink.row_free(2);
        assert_eq!(ink.paths.stats().pinned_textures, 0);
        assert!(
            actual.data() == expected.data(),
            "recording failure {failure}"
        );
    }
}

#[test]
fn oversized_retained_coverage_rasterizes_only_the_visible_region() {
    let Some(mut ink) = crate::test_device(Ink::new()) else {
        return;
    };
    for height in [20_000., ink.device.max_texture_dimension() as f32 - 1.] {
        let shape = Shape::elliptical((0., 0., 300., height), [(80., 40.); 4]);
        ink.begin(320., 200., 1.);
        ink.row_begin(1, (0., 0.), None);
        ink.fill(&shape, [10, 120, 220, 255], Transform::identity());
        ink.row_end(shape.rect);
        for y in [0., -height / 2., -height + 200.] {
            ink.begin(320., 200., 1.);
            ink.row_draw(1, (0., y), (0., y, 300., height));
            let actual = ink.finish().unwrap();
            ink.begin(320., 200., 1.);
            ink.fill(
                &shape,
                [10, 120, 220, 255],
                Transform::from_translate(0., y),
            );
            assert!(actual.data() == ink.finish().unwrap().data());
        }
        ink.row_free(1);
    }
}

#[test]
fn translated_layer_respects_stationary_outer_clip_or_refuses_lowering() {
    let Some(mut ink) = crate::test_device(Ink::new()) else {
        return;
    };
    ink.begin(100., 50., 1.);
    ink.push_clip(&Shape::rect((0., 0., 50., 50.)), Transform::identity());
    let lowered = ink.layer_begin(
        1,
        Transform::identity(),
        (0., 0.),
        (0., 0.),
        [40., 0., 1., 0., 1., 0., 0., 1.],
    );
    ink.fill(
        &Shape::rect((0., 0., 50., 50.)),
        [255, 0, 0, 255],
        Transform::from_translate(if lowered { 0. } else { 40. }, 0.),
    );
    if lowered {
        ink.layer_end();
    }
    ink.pop_clip();
    let pixels = ink.finish().unwrap();
    assert_eq!(pixels.pixel(45, 25).unwrap().green(), 0);
    assert_eq!(pixels.pixel(55, 25).unwrap().green(), 255);
}

#[test]
fn a2_counter_rejects_truncation_boundary_and_sign_crossings() {
    assert!(super::zero_interval(-0.25, 0., 0.));
    assert!(super::zero_interval(1.25, 0., 2.));
    assert!(super::zero_interval(-2.25, 3., 0.));
    assert!(!super::zero_interval(5.25, 0.25, 2.25));
    assert!(!super::zero_interval(-5.25, 0.25, 2.25));
    assert!(!super::zero_interval(0., 0., 0.));
}

#[test]
fn moved_rows_resnapshot_blends_and_backdrops_under_the_current_clip() {
    use exact_kernel::style::{BackdropFilter, BackdropOp};
    fn effect_row(b: &mut dyn Backend, origin: (f32, f32), pixels: &Arc<Pixmap>) {
        let ts = Transform::from_row(1., 0.15, -0.1, 1., origin.0, origin.1);
        b.push_opacity(0.71);
        b.fill(&Shape::rect((-8., -6., 68., 56.)), [30, 150, 230, 190], ts);
        for delta in [0., 2., 4.] {
            b.push_clip(
                &Shape::new((delta, delta, 52. - delta, 40. - delta), [7.; 4]),
                ts,
            );
        }
        b.backdrop_filter(
            &Shape::elliptical((-5., -3., 62., 52.), [(12., 8.); 4]),
            &BackdropFilter(vec![BackdropOp::Blur(4.), BackdropOp::Saturate(0.3)]),
            ts,
        );
        for (n, mode) in [1, 3, 2].into_iter().enumerate() {
            b.island_image(
                pixels.clone(),
                (-2. + n as f32 * 9., 1. + n as f32 * 7., 35., 27.),
                ts,
                mode,
            );
        }
        for _ in 0..3 {
            b.pop_clip();
        }
        b.pop_opacity();
    }
    let Some(mut ink) = crate::test_device(Ink::new()) else {
        return;
    };
    let mut pixels = Pixmap::new(2, 2).unwrap();
    pixels.fill(tiny_skia::Color::from_rgba8(220, 50, 100, 170));
    let pixels = Arc::new(pixels);
    for scale in [1., 1.5, 2.] {
        ink.begin(130., 100., scale);
        ink.row_begin(1, (14., 10.), None);
        effect_row(&mut ink, (14., 10.), &pixels);
        ink.row_end((-8., -6., 68., 56.));
        for origin in [(0., 0.), (-18., -12.), (72., 44.), (112., 84.)] {
            let mut frames = Vec::new();
            for retained in [true, false] {
                ink.begin(130., 100., scale);
                for n in 0..13 {
                    ink.fill(
                        &Shape::rect((n as f32 * 10., 0., 10., 100.)),
                        [(n * 31) as u8, 130, 170, 255],
                        Transform::identity(),
                    );
                }
                ink.push_clip(
                    &Shape::new((3., 2., 123., 95.), [8.; 4]),
                    Transform::identity(),
                );
                if retained {
                    assert!(ink.reusable(1, origin));
                    ink.row_draw(1, origin, (origin.0 - 8., origin.1 - 6., 68., 56.));
                } else {
                    effect_row(&mut ink, origin, &pixels);
                }
                ink.pop_clip();
                frames.push(ink.finish().unwrap());
            }
            let maximum = frames[0]
                .data()
                .iter()
                .zip(frames[1].data())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(maximum <= 1, "scale {scale}, origin {origin:?}: {maximum}");
        }
        ink.row_free(1);
    }
}
