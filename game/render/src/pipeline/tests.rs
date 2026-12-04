use super::*;

#[test]
fn first_primitive_draw_uses_fallback_while_worker_specializes() {
    let Some(gpu) = crate::test_device::device_or_skip(exact_gpu::fixture::device()) else {
        return;
    };
    let p = Pipelines::with_samples(&gpu.device, wgpu::TextureFormat::Rgba8Unorm, 1);
    assert_eq!(p.engine_pipeline_count(), 0);
    for key in [0, LEAN | SINGLE_CASCADE, LEAN | SINGLE_CASCADE | 4] {
        let selected = p.forward_variant(&gpu.device, key);
        let index = 2 * usize::from(key & 4 != 0);
        assert_eq!(selected, p.primitive_fallback[index].get().unwrap());
        let specialized = p.variants[key].wait();
        assert_eq!(specialized, p.forward_variant(&gpu.device, key));
    }
}

#[test]
fn model_preparation_compiles_only_requested_variants_and_reuses_them() {
    let Some(gpu) = crate::test_device::device_or_skip(exact_gpu::fixture::device()) else {
        return;
    };
    let mut p = Pipelines::with_samples(&gpu.device, wgpu::TextureFormat::Rgba8Unorm, 1);
    p.prepare_model(&gpu.device);
    let family = p.models.as_ref().unwrap();
    assert_eq!(family.count(), 0);
    assert!(family.forward.iter().all(|v| v.get().is_none()));
    assert!(family.shadow.iter().all(|v| v.get().is_none()));
    for key in [32 + 64, 3 + 32 + 64 + 128 + 256, 3 + 8 + 16] {
        let selected = p.model_variant(&gpu.device, key, false);
        let class = key & (4 | 8 | 16 | 64 | PREPASS);
        assert_eq!(
            selected,
            family.fallback[class | (key & 32)].get().unwrap(),
            "even the first draw of a family uses its ready fallback"
        );
        let pipeline = family.forward[key].wait();
        assert_eq!(pipeline, p.model_variant(&gpu.device, key, false));
    }
    for key in [0, 4 + 16 + 32] {
        let pipeline = p.model_variant(&gpu.device, key, true).clone();
        assert_eq!(&pipeline, p.model_variant(&gpu.device, key, true));
    }
    assert_eq!(
        family.forward.iter().filter(|v| v.get().is_some()).count(),
        3
    );
    assert_eq!(
        family.shadow.iter().filter(|v| v.get().is_some()).count(),
        3
    );
    assert_eq!(
        family.count(),
        family.forward.iter().filter(|v| v.get().is_some()).count()
            + family.shadow.iter().filter(|v| v.get().is_some()).count()
            + family.fallback.iter().filter(|v| v.get().is_some()).count()
            + family
                .camera_depth
                .iter()
                .filter(|v| v.get().is_some())
                .count()
    );
}

#[test]
fn startup_compiles_zero_engine_pipelines_and_each_lazy_accessor_counts_once() {
    let Some(gpu) = crate::test_device::device_or_skip(exact_gpu::fixture::device()) else {
        return;
    };
    let device = &gpu.device;
    let p = Pipelines::with_samples(device, wgpu::TextureFormat::Rgba8Unorm, 1);
    assert_eq!(p.engine_pipeline_count(), 0);
    assert!(p.pbr.get().is_none());
    assert!(p.shadow_shader.get().is_none());
    assert!(p.sky_shader.get().is_none());
    assert!(p.tone_shader.get().is_none());
    assert!(p.bloom_shader.get().is_none());

    let initialized_slots = |p: &Pipelines| -> u64 {
        p.variants.iter().filter(|s| s.get().is_some()).count() as u64
            + p.primitive_fallback
                .iter()
                .filter(|s| s.get().is_some())
                .count() as u64
            + p.camera_depth.iter().filter(|s| s.get().is_some()).count() as u64
            + p.shadow.iter().filter(|s| s.get().is_some()).count() as u64
            + u64::from(p.sky.get().is_some())
            + u64::from(p.sky_direct.get().is_some())
            + p.tone.iter().filter(|s| s.get().is_some()).count() as u64
            + p.bloom.iter().filter(|s| s.get().is_some()).count() as u64
            + u64::from(p.bright.get().is_some())
            + u64::from(p.bright_split.get().is_some())
            + u64::from(p.bright_join.get().is_some())
    };
    assert_eq!(initialized_slots(&p), 0);

    let mut expected = 0u64;
    let mut check_once = |f: &dyn Fn() -> *const wgpu::RenderPipeline| {
        let first = f();
        expected += 1;
        assert_eq!(p.engine_pipeline_count(), expected);
        assert_eq!(initialized_slots(&p), expected);
        assert_eq!(f(), first, "second lookup returns the cached pipeline");
        assert_eq!(p.engine_pipeline_count(), expected);
    };

    check_once(&|| p.sky(device) as *const _);
    assert!(p.sky_shader.get().is_some());
    assert!(
        p.pbr.get().is_none() && p.tone_shader.get().is_none() && p.bloom_shader.get().is_none()
    );
    check_once(&|| p.sky_direct(device) as *const _);

    check_once(&|| p.tone(device, false) as *const _);
    assert!(p.tone_shader.get().is_some());
    check_once(&|| p.tone(device, true) as *const _);

    check_once(&|| p.bloom(device, false) as *const _);
    assert!(p.bloom_shader.get().is_some());
    check_once(&|| p.bloom(device, true) as *const _);
    check_once(&|| p.bright(device) as *const _);
    check_once(&|| p.bright_split(device) as *const _);
    check_once(&|| p.bright_join(device) as *const _);

    check_once(&|| p.shadow(device, false) as *const _);
    assert!(p.shadow_shader.get().is_some());
    check_once(&|| p.shadow(device, true) as *const _);

    check_once(&|| p.camera_depth(device, false, false, false) as *const _);
    assert!(p.pbr.get().is_some());

    let before_forward = p.engine_pipeline_count();
    let _ = p.forward_variant(device, 0);
    p.wait_forward(0);
    p.wait_specializations();
    let expected_forward = before_forward + 1 + u64::from(p.early) + 1;
    assert_eq!(p.engine_pipeline_count(), expected_forward);
    assert_eq!(initialized_slots(&p), expected_forward);
    let specialized = p.forward_variant(device, 0) as *const _;
    assert_eq!(p.forward_variant(device, 0) as *const _, specialized);
    assert_eq!(p.engine_pipeline_count(), expected_forward);
}

#[test]
fn cull_and_environment_compile_lazily_and_count_once() {
    let Some(gpu) = crate::test_device::device_or_skip(exact_gpu::fixture::device()) else {
        return;
    };
    let cull = crate::cull::Cull::new(&gpu.device);
    let sibling = crate::cull::Cull::new_sharing(&gpu.device, &cull);
    assert_eq!(cull.pipeline_count(), 0);
    assert_eq!(sibling.pipeline_count(), 0);
    if cull.indirect_execution {
        for expected in 1..=3 {
            assert!(cull.warm_one(&gpu.device, None));
            assert_eq!(cull.pipeline_count(), expected);
            assert_eq!(sibling.pipeline_count(), expected);
        }
        assert!(!cull.warm_one(&gpu.device, None));
        assert!(!sibling.warm_one(&gpu.device, None));
        assert_eq!(cull.pipeline_count(), 3);
    }

    let mut env = crate::ibl::EnvironmentLight::new(&gpu.device, true);
    assert_eq!(env.pipeline_count(), 0);
    let mut sky = exact_game::Environment::default();
    env.prepare(&gpu.device, &gpu.queue, &sky, None);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    assert!(!env.encode(&gpu.device, None, &mut encoder, None, false));
    assert_eq!(env.updates, 0);
    assert_eq!(
        env.pipeline_count(),
        0,
        "deferred prefilter must not compile its pipeline before scene batches draw"
    );
    let _ = env.encode(&gpu.device, None, &mut encoder, None, true);
    assert_eq!(env.updates, 1);
    assert_eq!(env.pipeline_count(), 1);
    sky.zenith = [0.6, 0.2, 0.1];
    env.prepare(&gpu.device, &gpu.queue, &sky, None);
    let _ = env.encode(&gpu.device, None, &mut encoder, None, true);
    assert_eq!(env.updates, 2);
    assert_eq!(env.pipeline_count(), 1, "prefilter pipeline counts once");

    let map_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lazy env map"),
        size: wgpu::Extent3d {
            width: 4,
            height: 2,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let map_view = map_tex.create_view(&Default::default());
    let map = |digest| crate::ibl::MapSource {
        view: &map_view,
        digest,
        rgbm: 0.,
        rotation: 0.,
        intensity: 1.,
    };
    env.prepare(&gpu.device, &gpu.queue, &sky, Some(map(1)));
    assert!(!env.encode(&gpu.device, None, &mut encoder, None, false));
    assert_eq!(env.pipeline_count(), 2, "authored map compiles SH pipeline");
    env.prepare(&gpu.device, &gpu.queue, &sky, Some(map(2)));
    assert!(!env.encode(&gpu.device, None, &mut encoder, None, false));
    assert_eq!(env.pipeline_count(), 2, "SH pipeline counts once");
    gpu.queue.submit([encoder.finish()]);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}

#[test]
fn minimal_direct_frame_skips_unused_engine_pipelines_and_tracks_lazy_growth() {
    use exact_game::*;

    let Some(gpu) = crate::test_device::device_or_skip(exact_gpu::fixture::device()) else {
        return;
    };
    let mut renderer = crate::Renderer::with_samples(
        &gpu.device,
        &gpu.queue,
        wgpu::TextureFormat::Rgba8Unorm,
        SceneSamples::One,
    );
    let startup_quads = renderer.quads.work_pipelines();
    assert_eq!(renderer.pipelines.engine_pipeline_count(), 0);
    assert_eq!(renderer.cull.pipeline_count(), 0);
    assert_eq!(renderer.environment.pipeline_count(), 0);
    assert_eq!(renderer.water.pipeline_count(), 0);
    assert_eq!(renderer.residency_work().pipeline_creations, startup_quads);

    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lazy startup target"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());

    let minimal = crate::FrameInput {
        environment: Environment {
            background: Some([0.2; 3].into()),
            fog: None,
            bloom: None,
            tone_mapping: ToneMapping::None,
            ..Default::default()
        },
        ..Default::default()
    };
    for _ in 0..2 {
        renderer.draw(&view, (64, 64), &minimal);
    }
    assert_eq!(renderer.pipelines.engine_pipeline_count(), 0);
    assert_eq!(renderer.cull.pipeline_count(), 0);
    assert_eq!(renderer.environment.pipeline_count(), 0);
    assert_eq!(renderer.water.pipeline_count(), 0);
    assert_eq!(renderer.residency_work().pipeline_creations, startup_quads);

    let hdr_sky_bloom = crate::FrameInput {
        environment: Environment {
            background: None,
            fog: None,
            bloom: Some(Bloom::default()),
            tone_mapping: ToneMapping::Aces,
            ..Default::default()
        },
        ..Default::default()
    };
    renderer.draw(&view, (64, 64), &hdr_sky_bloom);
    let after_post = renderer.residency_work().pipeline_creations;
    assert!(renderer.pipelines.engine_pipeline_count() > 0);
    assert_eq!(renderer.cull.pipeline_count(), 0);
    assert_eq!(renderer.environment.pipeline_count(), 0);
    assert!(after_post > startup_quads);

    renderer.draw(&view, (64, 64), &hdr_sky_bloom);
    assert_eq!(renderer.residency_work().pipeline_creations, after_post);

    let mut world = World::new(60, 1);
    world.spawn((Transform::default(), Mesh::cube(1.)));
    crate::Feed::default().feed(&world, &mut renderer).unwrap();
    renderer.draw(&view, (64, 64), &hdr_sky_bloom);
    renderer.pipelines.wait_specializations();
    let after_scene = renderer.residency_work().pipeline_creations;
    assert!(after_scene > after_post);
    assert_eq!(renderer.environment.pipeline_count(), 1);
    if renderer.cull.indirect_execution {
        assert_eq!(renderer.cull.pipeline_count(), 3);
    }
    // The next submitted frame observes any worker specialization finished after the scene frame.
    renderer.draw(&view, (64, 64), &hdr_sky_bloom);
    let steady = renderer.residency_work();
    assert!(steady.pipeline_creations >= after_scene);
    renderer.draw(&view, (64, 64), &hdr_sky_bloom);
    assert_eq!(
        renderer.residency_work().since(steady).pipeline_creations,
        0
    );

    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}
