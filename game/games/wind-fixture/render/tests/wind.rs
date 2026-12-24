#[path = "../../../../render/tests/fixture/device.rs"]
mod gpu_test;
use exact_game_render::exact_gpu::{self, fixture, wgpu, Frame, Surface};
use exact_game_render::{Hooks, ModelExecutor, WorldSurface};
use wind_fixture_logic::WindGame;
use wind_fixture_render::{shader_dir, shaders, Wind};

fn frame(now_ms: f64) -> Frame {
    Frame {
        width: 320.,
        height: 180.,
        scale: 1.,
        headroom: 1.,
        now_ms,
        seekable: true,
        period_ms: 0.,
        children_generation: 0,
        shader_generation: 0,
    }
}

/// Two frames half a second apart, and the world hash after them.
fn film<H: Hooks>(gpu: &exact_gpu::Gpu) -> (fixture::Pixels, fixture::Pixels, u64) {
    let mut surface = WorldSurface::<WindGame, ModelExecutor, true, H>::default();
    surface.device_ready(gpu.device.features(), gpu.device.limits());
    surface.bind(&[], None).unwrap();
    // The first frames build and validate the hook pipelines.
    for ms in [0., 16., 33.] {
        fixture::render(gpu, &mut surface, &frame(ms)).unwrap();
    }
    let early = fixture::render(gpu, &mut surface, &frame(1000.)).unwrap().0;
    let late = fixture::render(gpu, &mut surface, &frame(1500.)).unwrap().0;
    assert!(surface.take_error().is_none());
    (early, late, surface.sim().unwrap().world().hash())
}

#[test]
fn reeds_sway_under_a_dusk_sky_without_touching_the_simulation() {
    let Some(gpu) = gpu_test::device_or_skip(fixture::device()) else {
        return;
    };
    let pack = exact_gpu::Registry {
        surfaces: &[],
        shaders: shaders::SHADERS,
    };
    exact_gpu::shaders::load_dir(&shader_dir(), &pack).unwrap();
    let (still, still_later, plain_hash) = film::<()>(&gpu);
    let (windy, windy_later, windy_hash) = film::<Wind>(&gpu);
    windy.save("wind-dusk");
    // The engine draws the field the same at both times; the wind moves it.
    assert_eq!(still, still_later, "nothing moves without the hooks");
    assert_ne!(windy, windy_later, "the reeds sway between frames");
    assert_eq!(plain_hash, windy_hash, "hooks never change the simulation");
    // Top centre is sky: the engine's is cool, the dusk pack's is warm.
    let (engine, dusk) = (still.at(160, 4), windy.at(160, 4));
    assert!(engine[2] > engine[0], "engine sky {engine:?}");
    assert!(dusk[0] > dusk[2] && dusk != engine, "dusk sky {dusk:?}");

    // Keep the sky interface and make its selected precision visible. The first
    // odd integer above 2048 rounds down in half precision.
    let sky = exact_gpu::shaders::shader_source(shaders::sky::NAME).unwrap();
    let probe = sky.replace(
        "vec3f(color)",
        "select(vec3f(2, 0, 0), vec3f(0, 2, 0), f32(shading(2049.0)) == 2048.0)",
    );
    assert_ne!(probe, sky);
    exact_gpu::shaders::set_shader(
        shaders::sky::NAME,
        probe,
        Some(shaders::sky::INTERFACE_DIGEST),
    )
    .unwrap();
    let fallback = fixture::device_without(
        wgpu::Features::SHADER_F16 | wgpu::Features::SHADER_EARLY_DEPTH_TEST,
    )
    .unwrap();
    for device in [&gpu, &fallback] {
        let pixel = film::<Wind>(device).0.at(160, 4);
        let half = device
            .device
            .features()
            .contains(wgpu::Features::SHADER_F16);
        let channel = usize::from(half);
        assert!(
            pixel[channel] > 150 && pixel[1 - channel] < 20,
            "half={half} {pixel:?}"
        );
    }
}
