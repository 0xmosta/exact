use super::*;
use crate::{FrameView, HookGpu, Hooks, RenderError, RenderWorld, WorldSurface};
use exact_game::{
    emitter, Args, Bloom, Camera, Emitter, Environment, Game, Input, Material, Mesh, SceneSamples,
    ToneMapping, Transform, Vec3, World,
};
use exact_gpu::{fixture, Frame, Surface, Value};

#[derive(Default, Args)]
struct TargetArgs {
    #[live]
    single: bool,
    #[live]
    bloom: bool,
    #[live]
    particles: bool,
    #[live]
    fov: f32,
}

struct TargetGame;
impl Game for TargetGame {
    const ID: &'static str = "hook-targets-regression";
    type Args = TargetArgs;
    fn samples(args: &TargetArgs) -> SceneSamples {
        if args.single {
            SceneSamples::One
        } else {
            SceneSamples::Four
        }
    }
    fn setup(world: &mut World, args: &TargetArgs) {
        world.insert_resource(Environment {
            background: Some([0.; 3].into()),
            bloom: args.bloom.then(Bloom::default),
            fog: None,
            tone_mapping: ToneMapping::None,
            ..Default::default()
        });
        let fov = if args.fov > 0. { args.fov } else { 60. };
        world.spawn_named(
            "cam",
            (
                Transform::at(0., 0., 5.),
                Camera {
                    fov_y_degrees: fov,
                    ..Camera::default()
                },
            ),
        );
        world.spawn((
            Transform::default(),
            Mesh::cube(2.),
            Material::glow([3.0, 0.0, 0.0]),
        ));
        if args.particles {
            world.spawn((
                Transform::at(0., 0., 2.),
                Emitter {
                    rate: 0.,
                    lifetime: 30.,
                    speed: 0.,
                    gravity: Vec3::ZERO,
                    size: [1.; 2],
                    color: [[0., 0., 0., 0.5]; 2],
                    additive: false,
                    ..Default::default()
                }
                .burst(1),
            ));
            emitter::step(world);
            emitter::step(world);
        }
    }
    fn tick(_: &mut World, _: &Input, _: &TargetArgs) {}
    fn paused(_: &TargetArgs) -> bool {
        true
    }
}

const SHADER: &str = r#"
@group(0) @binding(0) var color: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_2d<f32>;
@group(0) @binding(2) var opaque_depth: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.3, 1.0);
}
@fragment fn surface(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let c = textureLoad(color, vec2i(p.xy), 0);
    let d = textureLoad(depth, vec2i(p.xy), 0).r;
    // Scale opaque red below bloom threshold (1.0) so bloom output distinguishes
    // `targets.resolved` from the still-bright opaque snapshot in `scene.color`.
    return vec4f(c.r * 0.2, select(0.0, 0.2, d > 0.0), 0.6, 1.0);
}
@fragment fn post(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let c = textureLoad(color, vec2i(p.xy), 0);
    let d = textureLoad(depth, vec2i(p.xy), 0).r;
    let od = textureLoad(opaque_depth, vec2i(p.xy), 0).r;
    // Tint green by final depth and add blue when opaque depth hits geometry so
    // post output distinguishes both optional depth bindings from their fallbacks.
    return vec4f(
        c.r,
        c.g + select(0.25, 0.5, d > 0.0),
        c.b + select(0.0, 0.35, od > 0.0),
        1.0,
    );
}
"#;

struct CachedGpu {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    surface: wgpu::RenderPipeline,
    post: wgpu::RenderPipeline,
    fallback: wgpu::TextureView,
}

impl CachedGpu {
    fn new(device: &wgpu::Device, samples: u32) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("targets test shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("targets test layout"),
            entries: &[0, 1, 2].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("targets test pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |entry, count, depth: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba16Float,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: depth.then_some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
        };
        let fallback = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("targets test fallback"),
                size: wgpu::Extent3d {
                    width: 256,
                    height: 256,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        Self {
            device: device.clone(),
            surface: make("surface", samples, true),
            post: make("post", 1, false),
            layout,
            fallback,
        }
    }

    fn bind(
        &self,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        opaque_depth: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("targets test bind"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(opaque_depth),
                },
            ],
        })
    }
}

#[derive(Default)]
struct DynamicHooks {
    needs: Needs,
    not_drawable: bool,
    gpu: Option<CachedGpu>,
    surface_bind: Option<(u64, wgpu::BindGroup)>,
    post_bind: Option<((u64, bool, bool), wgpu::BindGroup)>,
    surface_binds_created: u64,
    post_binds_created: u64,
    last_gen: u64,
    last_surface_gen: u64,
    last_post_gen: u64,
    last_post_flags: Option<(bool, bool)>,
    stages: Vec<&'static str>,
}

impl Hooks for DynamicHooks {
    fn prepare(
        &mut self,
        gpu: &HookGpu<'_>,
        view: &FrameView<'_>,
        _: &RenderWorld<'_>,
    ) -> Result<(), RenderError> {
        self.stages.clear();
        self.stages.push("prepare");
        self.last_post_flags = None;
        if self.gpu.is_none() {
            self.gpu = Some(CachedGpu::new(gpu.device, view.sample_count));
        }
        Ok(())
    }

    fn needs(&self) -> Needs {
        self.needs
    }

    fn drawable(&self) -> bool {
        !self.not_drawable
    }

    fn compute(
        &mut self,
        _: &mut wgpu::CommandEncoder,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        self.last_gen = view.targets_generation;
        Ok(())
    }

    fn surface(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        scene: &SceneCopy<'_>,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        self.stages.push("surface");
        self.last_surface_gen = view.targets_generation;
        let gpu = self.gpu.as_ref().unwrap();
        if self
            .surface_bind
            .as_ref()
            .is_none_or(|(g, _)| *g != view.targets_generation)
        {
            self.surface_bind = Some((
                view.targets_generation,
                gpu.bind(scene.color, scene.depth, &gpu.fallback),
            ));
            self.surface_binds_created += 1;
        }
        pass.set_pipeline(&gpu.surface);
        pass.set_bind_group(0, &self.surface_bind.as_ref().unwrap().1, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    fn post(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &PostInputs<'_>,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        self.stages.push("post");
        self.last_post_gen = view.targets_generation;
        self.last_post_flags = Some((inputs.depth.is_some(), inputs.opaque_depth.is_some()));
        let gpu = self.gpu.as_ref().unwrap();
        let key = (
            view.targets_generation,
            inputs.depth.is_some(),
            inputs.opaque_depth.is_some(),
        );
        if self.post_bind.as_ref().is_none_or(|(k, _)| *k != key) {
            let depth = inputs.depth.unwrap_or(&gpu.fallback);
            let opaque_depth = inputs.opaque_depth.unwrap_or(&gpu.fallback);
            self.post_bind = Some((key, gpu.bind(inputs.input, depth, opaque_depth)));
            self.post_binds_created += 1;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("targets test post"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: inputs.output,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(0., 0., view.pixels.0 as f32, view.pixels.1 as f32, 0., 1.);
        pass.set_pipeline(&gpu.post);
        pass.set_bind_group(0, &self.post_bind.as_ref().unwrap().1, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    fn device_lost(&mut self) {
        // Deliberately keep `needs` and cache counters across renderer recreations so tests
        // can observe monotonic `targets_generation` invalidation across MSAA changes too.
        self.gpu = None;
        self.surface_bind = None;
        self.post_bind = None;
    }
}

fn frame(width: f32, height: f32) -> Frame {
    Frame {
        width,
        height,
        scale: 1.,
        now_ms: 0.,
        seekable: true,
        period_ms: 0.,
        children_generation: 0,
        shader_generation: 0,
        headroom: 1.,
    }
}

fn bind_args(single: bool, bloom: bool, particles: bool, fov: f32) -> [Value; 4] {
    [
        Value::Bool(single),
        Value::Bool(bloom),
        Value::Bool(particles),
        Value::Number(f64::from(fov)),
    ]
}

#[test]
fn hook_targets_counts_bytes_and_aliasing_for_all_needs_combinations() {
    let Some(gpu) = crate::test_device::device_or_skip(fixture::device()) else {
        return;
    };
    let pipelines = Pipelines::configured(&gpu.device, wgpu::TextureFormat::Rgba8Unorm, 4, false);
    let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("targets unit uniform"),
        size: (crate::frame::FLOATS * 4) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let base = Targets::with_retention(
        &gpu.device,
        (64, 64),
        &pipelines.tone_layout,
        &uniform,
        true,
        4,
    );
    for (needs, textures, bpp, aliased) in [
        (Needs::SCENE_COPY, 2, 12, false),
        (Needs::HDR_POST, 1, 8, false),
        (Needs::FINAL_DEPTH, 1, 4, false),
        (Needs::SCENE_COPY | Needs::HDR_POST, 2, 12, true),
        (Needs::SCENE_COPY | Needs::FINAL_DEPTH, 3, 16, false),
        (Needs::HDR_POST | Needs::FINAL_DEPTH, 2, 12, false),
        (
            Needs::SCENE_COPY | Needs::HDR_POST | Needs::FINAL_DEPTH,
            3,
            16,
            true,
        ),
    ] {
        let ht = HookTargets::new(&gpu.device, &base, &pipelines, &uniform, needs);
        assert_eq!(ht.texture_count(), textures, "{needs:?}");
        assert_eq!(ht.bytes_per_pixel(), bpp, "{needs:?}");
        if aliased {
            let scene = ht.scene().unwrap();
            let post = ht.post(&base.resolved, needs).unwrap();
            assert_eq!(post.output, scene.color, "post output aliases scene.color");
            assert_ne!(
                post.output, post.input,
                "post input and output stay disjoint"
            );
        }
    }
}

#[test]
fn targets_generation_tracks_view_lifetime_and_supports_bind_group_caching() {
    let Some(gpu) = crate::test_device::device_or_skip(fixture::device()) else {
        return;
    };
    let mut surface = WorldSurface::<TargetGame, (), false, DynamicHooks>::default();
    surface
        .bind(&bind_args(false, false, true, 60.), None)
        .unwrap();
    surface.render_hooks_mut().needs = Needs::HDR_POST;

    // Frame 1 creates HDR_POST HookTargets; steady Frame 2 keeps the same generation and cache.
    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    assert!(
        surface.renderer_for_test().unwrap().quads.particles_drawn(),
        "fixture must draw particles so the look frame swaps targets"
    );
    let gen1 = surface.render_hooks().last_post_gen;
    assert!(gen1 >= 1);
    assert_eq!(surface.render_hooks().post_binds_created, 1);

    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    assert_eq!(surface.render_hooks().last_post_gen, gen1);
    assert_eq!(surface.render_hooks().post_binds_created, 1);

    // Particle-counting look swaps live targets -> look_hdr and back; generation bumps
    // on each swap so cached bind groups never outlive a `self.targets` swap.
    let reply = surface
        .agent(r#"{"op":"state","look":true,"width":64,"height":64}"#)
        .unwrap();
    assert!(reply.contains("\"look\""), "{reply}");
    let look_gen = surface.render_hooks().last_post_gen;
    assert!(
        look_gen > gen1,
        "look swap bumps generation: {gen1} -> {look_gen}"
    );

    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    let after_look = surface.render_hooks().last_post_gen;
    assert!(
        after_look > look_gen,
        "end_look restore bumps generation monotonically: {look_gen} -> {after_look}"
    );
    let post_binds = surface.render_hooks().post_binds_created;
    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    assert_eq!(surface.render_hooks().last_post_gen, after_look);
    assert_eq!(surface.render_hooks().post_binds_created, post_binds);

    // Needs upgrade (HDR_POST -> SCENE_COPY | HDR_POST) bumps generation.
    surface.render_hooks_mut().needs = Needs::SCENE_COPY | Needs::HDR_POST;
    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    let upgraded_gen = surface.render_hooks().last_surface_gen;
    assert!(upgraded_gen > after_look);
    assert_eq!(surface.render_hooks().last_post_gen, upgraded_gen);
    assert_eq!(surface.render_hooks().surface_binds_created, 1);

    // Bucket resize (64 -> 128) bumps generation and invalidates cached bind groups.
    fixture::render(&gpu, &mut surface, &frame(100., 100.)).unwrap();
    let resized_gen = surface.render_hooks().last_surface_gen;
    assert!(resized_gen > upgraded_gen);
    assert_eq!(surface.render_hooks().last_post_gen, resized_gen);
    assert_eq!(surface.render_hooks().surface_binds_created, 2);

    // Steady frame at the resized bucket hits cache.
    fixture::render(&gpu, &mut surface, &frame(100., 100.)).unwrap();
    assert_eq!(surface.render_hooks().last_surface_gen, resized_gen);
    assert_eq!(surface.render_hooks().surface_binds_created, 2);

    // MSAA sample-count change recreates the renderer with a strictly higher generation.
    surface
        .bind(&bind_args(true, false, false, 60.), None)
        .unwrap();
    fixture::render(&gpu, &mut surface, &frame(100., 100.)).unwrap();
    let msaa_gen = surface.render_hooks().last_surface_gen;
    assert!(msaa_gen > resized_gen, "{resized_gen} -> {msaa_gen}");
    assert_eq!(surface.render_hooks().surface_binds_created, 3);
}

#[test]
fn conditional_scene_copy_retains_union_and_none_releases() {
    let Some(gpu) = crate::test_device::device_or_skip(fixture::device()) else {
        return;
    };
    for single in [false, true] {
        let mut surface = WorldSurface::<TargetGame, (), false, DynamicHooks>::default();
        surface
            .bind(&bind_args(single, true, false, 60.), None)
            .unwrap();
        let f = frame(64., 64.);

        // Frame 1: full union SCENE_COPY | HDR_POST | FINAL_DEPTH.
        // Verifies aliased PostInputs::output == SceneCopy::color, attachmentBytes,
        // bloom source binding, and full render output at both 1× and 4× MSAA.
        surface.render_hooks_mut().needs = Needs::SCENE_COPY | Needs::HDR_POST | Needs::FINAL_DEPTH;
        let (full_pixels, _) = fixture::render(&gpu, &mut surface, &f).unwrap();
        assert!(surface.error().is_none(), "{:?}", surface.error());
        let gen1 = surface.render_hooks().last_post_gen;
        assert_eq!(surface.render_hooks().last_post_flags, Some((true, true)));
        assert_eq!(
            surface.render_hooks().stages,
            ["prepare", "surface", "post"]
        );
        let active_needs = surface.render_hooks().needs;
        let creations_after_full = surface.stats_for_test().texture_creations;
        let (bloom_binds, aliased_post_view) = {
            let renderer = surface.renderer_for_test().unwrap();
            let ht = renderer.hook_targets.as_ref().unwrap();
            assert_eq!(ht.texture_count(), 3);
            assert_eq!(ht.bytes_per_pixel(), 16);
            let scene = ht.scene().unwrap();
            let post = ht.post(&renderer.targets.resolved, active_needs).unwrap();
            assert_eq!(post.output, scene.color);
            assert_ne!(post.output, post.input);
            let bloom = renderer.bloom.as_ref().unwrap();
            assert_eq!(bloom.source_view(), post.output);
            (bloom.binds.clone(), post.output.clone())
        };
        let state: serde_json::Value =
            serde_json::from_str(&surface.agent(r#"{"op":"state"}"#).unwrap()).unwrap();
        let base_bpp = if single { 12 } else { 56 };
        assert_eq!(
            state["world"]["renderHooks"]["attachmentBytes"].as_u64(),
            Some(64 * 64 * (base_bpp + 16))
        );
        let center = full_pixels.at(32, 32);
        let edge = full_pixels.at(2, 2);
        assert!(edge[2] > 150, "single={single} edge={edge:?}");
        assert!(
            u16::from(center[0]) > u16::from(edge[0]) + 20
                && u16::from(center[1]) > u16::from(edge[1]) + 20
                && u16::from(center[2]) > u16::from(edge[2]) + 30,
            "single={single} center={center:?} edge={edge:?}"
        );
        assert_eq!(surface.render_hooks().post_binds_created, 1);

        // Frame 2: drop only SCENE_COPY (keeping HDR_POST | FINAL_DEPTH).
        // Retains allocated attachments and generation while toggling `opaque_depth` off;
        // post must rebind to the fallback instead of sampling stale retained opaque depth.
        surface.render_hooks_mut().needs = Needs::HDR_POST | Needs::FINAL_DEPTH;
        let (post_depth_pixels, _) = fixture::render(&gpu, &mut surface, &f).unwrap();
        assert!(surface.error().is_none(), "{:?}", surface.error());
        assert_eq!(surface.render_hooks().stages, ["prepare", "post"]);
        assert_eq!(surface.render_hooks().last_post_gen, gen1);
        assert_eq!(surface.render_hooks().last_post_flags, Some((true, false)));
        assert_eq!(surface.render_hooks().post_binds_created, 2);
        assert_eq!(
            surface.stats_for_test().texture_creations,
            creations_after_full
        );
        // Ambient lighting on the cube contributes a small blue component (~24 sRGB),
        // whereas sampling stale `opaque_depth` (+0.35 linear) would push blue > 150.
        assert!(
            post_depth_pixels.at(32, 32)[2] < 60,
            "single={single} post must not sample stale opaque_depth: {:?}",
            post_depth_pixels.at(32, 32)
        );

        // Frame 3: drop FINAL_DEPTH too (non-empty subset: HDR_POST).
        // Retains allocated attachments without churning textures, bloom, or generation,
        // while toggling `depth` off and rebinding post to the fallback.
        surface.render_hooks_mut().needs = Needs::HDR_POST;
        let (post_only_pixels, _) = fixture::render(&gpu, &mut surface, &f).unwrap();
        assert!(surface.error().is_none(), "{:?}", surface.error());
        assert_eq!(surface.render_hooks().stages, ["prepare", "post"]);
        assert_eq!(surface.render_hooks().last_post_gen, gen1);
        assert_eq!(surface.render_hooks().last_post_flags, Some((false, false)));
        assert_eq!(surface.render_hooks().post_binds_created, 3);
        assert_eq!(
            surface.stats_for_test().texture_creations,
            creations_after_full
        );
        let renderer = surface.renderer_for_test().unwrap();
        assert_eq!(
            renderer.hook_targets.as_ref().unwrap().needs,
            Needs::SCENE_COPY | Needs::HDR_POST | Needs::FINAL_DEPTH
        );
        let bloom = renderer.bloom.as_ref().unwrap();
        assert_eq!(bloom.binds, bloom_binds);
        assert_eq!(bloom.source_view(), &aliased_post_view);
        // No surface blue on edge, post green tint drops without final depth, and forward cube resolves.
        assert!(
            post_only_pixels.at(2, 2)[2] < 20 && post_only_pixels.at(2, 2)[1] > 40,
            "single={single} post_only edge={:?}",
            post_only_pixels.at(2, 2)
        );
        assert!(
            u16::from(post_depth_pixels.at(32, 32)[1])
                > u16::from(post_only_pixels.at(32, 32)[1]) + 20,
            "single={single} final depth toggle: with={:?} without={:?}",
            post_depth_pixels.at(32, 32),
            post_only_pixels.at(32, 32)
        );
        assert!(
            post_only_pixels.at(32, 32)[0] > 150,
            "single={single} forward cube resolved into post input: {:?}",
            post_only_pixels.at(32, 32)
        );

        // Frame 4: drop HDR_POST, keep SCENE_COPY. Bloom & tone must both rebind to
        // `targets.resolved` (all channels < 1.0) rather than reading the bright red
        // opaque snapshot (`3.0`) still sitting in `scene.color`.
        surface.render_hooks_mut().needs = Needs::SCENE_COPY;
        let (surface_only_pixels, _) = fixture::render(&gpu, &mut surface, &f).unwrap();
        assert_eq!(surface.render_hooks().stages, ["prepare", "surface"]);
        assert_eq!(surface.render_hooks().last_surface_gen, gen1);
        assert_eq!(
            surface.stats_for_test().texture_creations,
            creations_after_full
        );
        {
            let renderer = surface.renderer_for_test().unwrap();
            let bloom = renderer.bloom.as_ref().unwrap();
            assert_eq!(bloom.binds, bloom_binds);
            assert_eq!(bloom.source_view(), &renderer.targets.resolved);
        }
        // Surface writes blue without post's green, and halo beside cube has zero red bloom.
        assert!(
            surface_only_pixels.at(2, 2)[2] > 150 && surface_only_pixels.at(2, 2)[1] < 20,
            "single={single} surface_only edge={:?}",
            surface_only_pixels.at(2, 2)
        );
        assert!(
            surface_only_pixels.at(10, 32)[0] < 5,
            "single={single} bloom must not bleed red from scene.color: {:?}",
            surface_only_pixels.at(10, 32)
        );

        // Frame 5: restore full union; zero reallocations, cached surface bind group still valid,
        // and bloom rebinds back to the aliased post output.
        surface.render_hooks_mut().needs = Needs::SCENE_COPY | Needs::HDR_POST | Needs::FINAL_DEPTH;
        let (restored_pixels, _) = fixture::render(&gpu, &mut surface, &f).unwrap();
        assert_eq!(surface.render_hooks().last_surface_gen, gen1);
        assert_eq!(surface.render_hooks().surface_binds_created, 1);
        assert_eq!(surface.render_hooks().post_binds_created, 4);
        assert_eq!(
            surface.stats_for_test().texture_creations,
            creations_after_full
        );
        assert_eq!(
            surface
                .renderer_for_test()
                .unwrap()
                .bloom
                .as_ref()
                .unwrap()
                .source_view(),
            &aliased_post_view
        );
        assert_eq!(restored_pixels, full_pixels);

        // Frame 6: Needs::NONE releases HookTargets, bumps generation, and rebinds bloom to
        // `targets.resolved` (where the bright red cube produces a visible bloom halo at (10, 32),
        // confirming Frame 4's bloom-absence check above is non-vacuous).
        surface.render_hooks_mut().needs = Needs::NONE;
        let (none_pixels, _) = fixture::render(&gpu, &mut surface, &f).unwrap();
        let none_gen = surface.render_hooks().last_gen;
        assert!(none_gen > gen1);
        {
            let renderer = surface.renderer_for_test().unwrap();
            assert!(renderer.hook_targets.is_none());
            assert_eq!(
                renderer.bloom.as_ref().unwrap().source_view(),
                &renderer.targets.resolved
            );
        }
        assert!(
            none_pixels.at(10, 32)[0] > 20,
            "single={single} bright red cube must produce visible bloom halo: {:?}",
            none_pixels.at(10, 32)
        );
        let state: serde_json::Value =
            serde_json::from_str(&surface.agent(r#"{"op":"state"}"#).unwrap()).unwrap();
        assert_eq!(
            state["world"]["renderHooks"]["attachmentBytes"].as_u64(),
            Some(64 * 64 * base_bpp)
        );

        // Frame 7: requesting HDR_POST after NONE allocates only HDR_POST.
        surface.render_hooks_mut().needs = Needs::HDR_POST;
        fixture::render(&gpu, &mut surface, &f).unwrap();
        let hdr_only_gen = surface.render_hooks().last_post_gen;
        assert!(hdr_only_gen > none_gen);
        let ht = surface
            .renderer_for_test()
            .unwrap()
            .hook_targets
            .as_ref()
            .unwrap();
        assert_eq!(ht.needs, Needs::HDR_POST);
        assert_eq!(ht.texture_count(), 1);
        assert_eq!(ht.bytes_per_pixel(), 8);

        // Frame 8: a non-drawable hook frame releases HookTargets, rebinds bloom, and clears
        // hook attachment bytes even while `needs()` still reports attachment bits.
        surface.render_hooks_mut().not_drawable = true;
        fixture::render(&gpu, &mut surface, &f).unwrap();
        {
            let renderer = surface.renderer_for_test().unwrap();
            assert!(renderer.hook_targets.is_none());
            assert_eq!(
                renderer.bloom.as_ref().unwrap().source_view(),
                &renderer.targets.resolved
            );
        }
        let state: serde_json::Value =
            serde_json::from_str(&surface.agent(r#"{"op":"state"}"#).unwrap()).unwrap();
        assert_eq!(
            state["world"]["renderHooks"]["attachmentBytes"].as_u64(),
            Some(64 * 64 * base_bpp)
        );
        surface.render_hooks_mut().not_drawable = false;
        fixture::render(&gpu, &mut surface, &f).unwrap();
        assert!(surface.render_hooks().last_post_gen > hdr_only_gen);
    }

    // Non-drawable hook frame on the 1× no-bloom direct-frame path must also release
    // HookTargets, update attachmentBytes, and bump targets_generation.
    let mut direct_surface = WorldSurface::<TargetGame, (), false, DynamicHooks>::default();
    direct_surface
        .bind(&bind_args(true, false, false, 60.), None)
        .unwrap();
    let f = frame(64., 64.);
    direct_surface.render_hooks_mut().needs =
        Needs::SCENE_COPY | Needs::HDR_POST | Needs::FINAL_DEPTH;
    fixture::render(&gpu, &mut direct_surface, &f).unwrap();
    let gen_before = direct_surface.render_hooks().last_post_gen;
    assert_eq!(direct_surface.stats_for_test().direct_frames, 0);
    assert!(direct_surface
        .renderer_for_test()
        .unwrap()
        .hook_targets
        .is_some());

    direct_surface.render_hooks_mut().not_drawable = true;
    fixture::render(&gpu, &mut direct_surface, &f).unwrap();
    assert_eq!(
        direct_surface.stats_for_test().direct_frames,
        1,
        "1× no-bloom non-drawable frame must take the direct path"
    );
    assert!(direct_surface
        .renderer_for_test()
        .unwrap()
        .hook_targets
        .is_none());
    let state: serde_json::Value =
        serde_json::from_str(&direct_surface.agent(r#"{"op":"state"}"#).unwrap()).unwrap();
    assert_eq!(
        state["world"]["renderHooks"]["attachmentBytes"].as_u64(),
        Some(64 * 64 * 12)
    );

    direct_surface.render_hooks_mut().not_drawable = false;
    direct_surface.render_hooks_mut().needs = Needs::HDR_POST;
    fixture::render(&gpu, &mut direct_surface, &f).unwrap();
    assert!(direct_surface.render_hooks().last_post_gen > gen_before);
    let ht = direct_surface
        .renderer_for_test()
        .unwrap()
        .hook_targets
        .as_ref()
        .unwrap();
    assert_eq!(ht.needs, Needs::HDR_POST);
    assert_eq!(ht.texture_count(), 1);
    assert_eq!(ht.bytes_per_pixel(), 8);
}

#[test]
fn resolve_depth_skips_duplicate_uniform_writes() {
    let Some(gpu) = crate::test_device::device_or_skip(fixture::device()) else {
        return;
    };
    let mut surface = WorldSurface::<TargetGame, (), false, DynamicHooks>::default();
    surface
        .bind(&bind_args(false, false, false, 60.), None)
        .unwrap();
    surface.render_hooks_mut().needs = Needs::SCENE_COPY | Needs::FINAL_DEPTH;

    // Frame 1 resolves both opaque depth and final depth with identical projection/viewport.
    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    assert_eq!(
        surface
            .renderer_for_test()
            .unwrap()
            .hook_targets
            .as_ref()
            .unwrap()
            .depth_uniform_writes(),
        1
    );

    // Frame 2 with unchanged projection/viewport skips both writes.
    fixture::render(&gpu, &mut surface, &frame(64., 64.)).unwrap();
    assert_eq!(
        surface
            .renderer_for_test()
            .unwrap()
            .hook_targets
            .as_ref()
            .unwrap()
            .depth_uniform_writes(),
        1
    );

    // Viewport change within the same 64px bucket updates the uniform once.
    fixture::render(&gpu, &mut surface, &frame(48., 48.)).unwrap();
    assert_eq!(
        surface
            .renderer_for_test()
            .unwrap()
            .hook_targets
            .as_ref()
            .unwrap()
            .depth_uniform_writes(),
        2
    );

    // Projection change (FOV) updates the uniform once; steady frame after skips again.
    surface
        .world_for_test()
        .get_mut::<Camera>("cam")
        .unwrap()
        .fov_y_degrees = 90.;
    fixture::render(&gpu, &mut surface, &frame(48., 48.)).unwrap();
    assert_eq!(
        surface
            .renderer_for_test()
            .unwrap()
            .hook_targets
            .as_ref()
            .unwrap()
            .depth_uniform_writes(),
        3
    );
    fixture::render(&gpu, &mut surface, &frame(48., 48.)).unwrap();
    assert_eq!(
        surface
            .renderer_for_test()
            .unwrap()
            .hook_targets
            .as_ref()
            .unwrap()
            .depth_uniform_writes(),
        3
    );
}
