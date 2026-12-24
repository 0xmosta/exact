use super::*;
use crate::{FrameView, Hooks, RenderError, WorldSurface};
use exact_game::{
    emitter, Args, Bloom, Camera, Emitter, Environment, Game, Input, SceneSamples, ToneMapping,
    Transform, Vec3, World,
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
        world.spawn((Transform::at(0., 0., 5.), Camera::default()));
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

#[derive(Default)]
struct DynamicHooks {
    needs: Needs,
    hidden: bool,
    generation: u64,
}

impl Hooks for DynamicHooks {
    fn needs(&self) -> Needs {
        self.needs
    }

    fn drawable(&self) -> bool {
        !self.hidden
    }

    fn compute(
        &mut self,
        _: &mut wgpu::CommandEncoder,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        self.generation = view.targets_generation;
        Ok(())
    }

    fn post(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &PostInputs<'_>,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        assert_eq!(view.targets_generation, self.generation);
        assert_eq!(
            inputs.depth.is_some(),
            self.needs.contains(Needs::FINAL_DEPTH)
        );
        assert_eq!(
            inputs.opaque_depth.is_some(),
            self.needs.contains(Needs::SCENE_COPY)
        );
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: inputs.output,
                resolve_target: None,
                depth_slice: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        Ok(())
    }

    fn device_lost(&mut self) {}
}

type Canvas = WorldSurface<TargetGame, (), false, DynamicHooks>;

fn draw(gpu: &exact_gpu::Gpu, surface: &mut Canvas, width: f32, needs: Needs) -> u64 {
    surface.render_hooks_mut().needs = needs;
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
    fixture::render(gpu, surface, &frame).unwrap();
    assert!(surface.error().is_none(), "{:?}", surface.error());
    surface.render_hooks().generation
}

fn bytes(surface: &mut Canvas) -> u64 {
    let state: serde_json::Value =
        serde_json::from_str(&surface.agent(r#"{"op":"state"}"#).unwrap()).unwrap();
    state["world"]["renderHooks"]["attachmentBytes"]
        .as_u64()
        .unwrap()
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
        let mut ht = HookTargets::default();
        let work = ht.update(&gpu.device, &base, &pipelines, &uniform, needs);
        assert_eq!(work.textures, textures, "{needs:?}");
        assert_eq!(ht.bytes_per_pixel(), bpp, "{needs:?}");
        if aliased {
            let scene = ht.scene().unwrap();
            let post = ht.post(&base.resolved).unwrap();
            assert_eq!(post.output, scene.color, "post output aliases scene.color");
            assert_ne!(
                post.output, post.input,
                "post input and output stay disjoint"
            );
        }
    }
}

#[test]
fn generation_tracks_the_views_available_to_hooks() {
    let Some(gpu) = fixture::device_or_skip(fixture::device()) else {
        return;
    };
    let mut surface = Canvas::default();
    surface
        .bind(&[false, false, true].map(Value::Bool), None)
        .unwrap();
    let post = Needs::HDR_POST;
    let first = draw(&gpu, &mut surface, 64., post);
    assert_ne!(first, 0);
    assert_eq!(draw(&gpu, &mut surface, 64., post | Needs::ANIMATE), first);
    assert!(surface.renderer_for_test().unwrap().quads.particles_drawn());
    // Particle counting swaps the forward attachments but shares the resolved view.
    let reply = surface
        .agent(r#"{"op":"state","look":true,"width":64,"height":64}"#)
        .unwrap();
    assert!(reply.contains("\"look\""), "{reply}");
    assert_eq!(surface.render_hooks().generation, first);
    assert_eq!(draw(&gpu, &mut surface, 64., post), first);
    let both = post | Needs::SCENE_COPY;
    let changed = draw(&gpu, &mut surface, 64., both);
    assert!(changed > first);
    let larger = draw(&gpu, &mut surface, 100., both);
    assert!(larger > changed);
    assert_eq!(draw(&gpu, &mut surface, 99., both), larger);
    surface
        .bind(&[true, false, false].map(Value::Bool), None)
        .unwrap();
    assert!(draw(&gpu, &mut surface, 99., both) > larger);
}

#[test]
fn conditional_effects_release_unused_targets_and_keep_bloom() {
    let Some(gpu) = fixture::device_or_skip(fixture::device()) else {
        return;
    };
    for single in [false, true] {
        let mut surface = Canvas::default();
        surface
            .bind(&[single, true, false].map(Value::Bool), None)
            .unwrap();
        let base = if single { 12 } else { 56 };
        let all = Needs::SCENE_COPY | Needs::HDR_POST | Needs::FINAL_DEPTH;
        let first = draw(&gpu, &mut surface, 64., all);
        assert_eq!(bytes(&mut surface), 64 * 64 * (base + 16));
        let creations = surface.stats_for_test().texture_creations;
        let renderer = surface.renderer_for_test().unwrap();
        let bloom = renderer.bloom.as_ref().unwrap().binds.clone();
        let scene = renderer
            .hook_targets
            .as_ref()
            .unwrap()
            .color
            .clone()
            .unwrap();
        let generation = draw(&gpu, &mut surface, 64., Needs::SCENE_COPY);
        assert!(generation > first);
        assert_eq!(bytes(&mut surface), 64 * 64 * (base + 12));
        assert_eq!(surface.stats_for_test().texture_creations, creations);
        let renderer = surface.renderer_for_test().unwrap();
        assert_eq!(
            renderer.hook_targets.as_ref().unwrap().color.as_ref(),
            Some(&scene)
        );
        assert!(draw(&gpu, &mut surface, 64., all) > generation);
        assert_eq!(surface.stats_for_test().texture_creations, creations + 1);
        let renderer = surface.renderer_for_test().unwrap();
        assert_eq!(renderer.bloom.as_ref().unwrap().binds, bloom);
        draw(&gpu, &mut surface, 64., Needs::HDR_POST);
        assert_eq!(bytes(&mut surface), 64 * 64 * (base + 8));
        let renderer = surface.renderer_for_test().unwrap();
        assert!(!renderer.targets.retained);
        assert_eq!(
            renderer.hook_targets.as_ref().unwrap().needs,
            Needs::HDR_POST
        );

        draw(&gpu, &mut surface, 65., Needs::HDR_POST);
        assert_eq!(bytes(&mut surface), 128 * 64 * (base + 8));
        let before = draw(&gpu, &mut surface, 65., Needs::ANIMATE);
        assert!(surface.renderer_for_test().unwrap().hook_targets.is_none());
        assert_eq!(bytes(&mut surface), 128 * 64 * base);
        let active = draw(&gpu, &mut surface, 65., Needs::HDR_POST);
        assert!(active > before);
        surface.render_hooks_mut().hidden = true;
        draw(&gpu, &mut surface, 65., Needs::HDR_POST);
        assert!(surface.renderer_for_test().unwrap().hook_targets.is_none());
        assert_eq!(bytes(&mut surface), 128 * 64 * base);
        surface.render_hooks_mut().hidden = false;
        assert!(draw(&gpu, &mut surface, 65., Needs::NONE) > active);
    }
}

#[test]
fn direct_frame_releases_post_before_hooks_resume() {
    let Some(gpu) = fixture::device_or_skip(fixture::device()) else {
        return;
    };
    let mut surface = Canvas::default();
    surface
        .bind(&[true, false, false].map(Value::Bool), None)
        .unwrap();
    let before = draw(&gpu, &mut surface, 64., Needs::HDR_POST);
    assert_eq!(surface.stats_for_test().direct_frames, 0);
    surface.render_hooks_mut().hidden = true;
    draw(&gpu, &mut surface, 64., Needs::HDR_POST);
    assert_eq!(surface.stats_for_test().direct_frames, 1);
    assert!(surface.renderer_for_test().unwrap().hook_targets.is_none());
    assert_eq!(bytes(&mut surface), 64 * 64 * 12);
    // No new allocation can mask a missed invalidation on release.
    surface.render_hooks_mut().hidden = false;
    assert!(draw(&gpu, &mut surface, 64., Needs::NONE) > before);
}

#[test]
fn depth_upload_skips_identical_bytes_and_tracks_projection_size_and_split() {
    let Some(gpu) = fixture::device_or_skip(fixture::device()) else {
        return;
    };
    let mut surface = Canvas::default();
    surface
        .bind(&[false, false, false].map(Value::Bool), None)
        .unwrap();
    let both = Needs::SCENE_COPY | Needs::FINAL_DEPTH;
    draw(&gpu, &mut surface, 64., both);
    let targets = surface
        .renderer_for_test()
        .unwrap()
        .hook_targets
        .as_mut()
        .unwrap();
    // Observe writes to a readable replacement without changing the production buffer's usage.
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("depth upload"),
        size: depth_interface::depth::DepthView::SIZE as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let depth = targets.depth.as_mut().unwrap();
    depth.uniform = buffer.clone();
    depth.uploaded = None;
    let mut upload = |frame: &crate::FrameInput<'_>, width, split| {
        targets.prepare_depth(&gpu.queue, frame, (width, 64), split);
        gpu.queue.submit([]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        buffer.unmap();
        data
    };
    let mut frame = crate::FrameInput::default();
    let initial = upload(&frame, 64, 0.);
    assert_eq!(&initial[64..68], &64f32.to_le_bytes());
    // An unconditional write would erase this sentinel.
    gpu.queue.write_buffer(&buffer, 64, &42f32.to_le_bytes());
    assert_eq!(&upload(&frame, 64, 0.)[64..68], &42f32.to_le_bytes());
    let smaller = upload(&frame, 48, 0.);
    assert_eq!(&smaller[64..68], &48f32.to_le_bytes());
    let split = crate::VIEWMODEL_DEPTH;
    assert_eq!(&upload(&frame, 48, split)[72..76], &split.to_le_bytes());
    frame.proj = glam::Mat4::from_scale(glam::Vec3::splat(2.));
    assert_ne!(&upload(&frame, 48, split)[..64], &initial[..64]);
}
