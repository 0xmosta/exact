use super::*;
use exact_game_render::WorldSurface;
use exact_gpu::{fixture, Frame, Surface, Value};
use glass_fixture_logic::GlassFixture;

#[test]
fn glass_and_grade_share_the_snapshot_and_reuse_bindings() {
    let Some(gpu) = fixture::device_or_skip(fixture::device()) else {
        return;
    };
    let pack = exact_gpu::Registry {
        surfaces: &[],
        shaders: shaders::SHADERS,
    };
    exact_gpu::shaders::load_dir(std::path::Path::new(env!("EXACT_GAME_SHADERS")), &pack).unwrap();
    let mut surface = WorldSurface::<GlassFixture, (), false, Glass>::default();
    let draw = |surface: &mut WorldSurface<GlassFixture, (), false, Glass>, width| {
        let frame = Frame {
            width,
            height: 64.,
            scale: 1.,
            now_ms: 0.,
            seekable: true,
            period_ms: 0.,
            children_generation: 0,
            shader_generation: 0,
            headroom: 1.,
        };
        let pixels = fixture::render(&gpu, surface, &frame).unwrap().0;
        assert!(surface.error().is_none(), "{:?}", surface.error());
        pixels
    };
    let mut last = 0;
    for single in [false, true] {
        let args = |glass, grade, depth| [glass, grade, depth, single].map(Value::Bool);
        surface.bind(&args(true, true, true), None).unwrap();
        let full = draw(&mut surface, 64.);
        let passes = surface.render_hooks().gpu.get().unwrap();
        let snapshot = passes.snapshot.clone().unwrap();
        let grade = passes.grade.clone().unwrap();
        assert_eq!(snapshot.0, grade.0);
        assert!(grade.0 > last);
        let center = full.at(32, 32);
        let edge = full.at(2, 2);
        assert!(
            edge[2] > 150 && center[2].saturating_sub(edge[2]) > 30,
            "{center:?} {edge:?}"
        );
        assert!(
            center[0].saturating_sub(edge[0]) > 20 && center[1].saturating_sub(edge[1]) > 20,
            "{center:?} {edge:?}"
        );
        assert_eq!(draw(&mut surface, 64.), full);
        let passes = surface.render_hooks().gpu.get().unwrap();
        assert_eq!(passes.snapshot.as_ref(), Some(&snapshot));
        assert_eq!(passes.grade.as_ref(), Some(&grade));

        surface.bind(&args(false, true, true), None).unwrap();
        let with_depth = draw(&mut surface, 64.);
        assert!(with_depth.at(32, 32)[2] < 60, "stale opaque depth");
        assert!(surface.render_hooks().gpu.get().unwrap().snapshot.is_none());
        surface.bind(&args(false, true, false), None).unwrap();
        let grade_only = draw(&mut surface, 64.);
        assert!(
            with_depth.at(32, 32)[1].saturating_sub(grade_only.at(32, 32)[1]) > 20,
            "stale final depth"
        );
        assert!(grade_only.at(32, 32)[0] > 150);
        let edge = grade_only.at(2, 2);
        assert!(edge[2] < 20 && edge[1] > 40, "{edge:?}");

        surface.bind(&args(true, false, false), None).unwrap();
        let glass = draw(&mut surface, 64.);
        assert!(surface.render_hooks().gpu.get().unwrap().grade.is_none());
        let edge = glass.at(2, 2);
        assert!(edge[2] > 150 && edge[1] < 20, "{edge:?}");
        assert!(glass.at(10, 32)[0] < 5, "bright snapshot leaked into bloom");
        surface.bind(&args(false, false, false), None).unwrap();
        assert!(draw(&mut surface, 64.).at(10, 32)[0] > 20, "missing glow");
        surface.bind(&args(true, true, true), None).unwrap();
        assert_eq!(draw(&mut surface, 64.), full);

        let previous = surface
            .render_hooks()
            .gpu
            .get()
            .unwrap()
            .grade
            .clone()
            .unwrap();
        let wide = draw(&mut surface, 101.);
        let passes = surface.render_hooks().gpu.get().unwrap();
        let current = passes.grade.as_ref().unwrap();
        assert!(current.0 > previous.0);
        assert_ne!(current.1, previous.1);
        assert_eq!(passes.snapshot.as_ref().unwrap().0, current.0);
        assert_eq!(wide.at(50, 32), center);
        last = current.0;
    }
}
