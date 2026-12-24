use exact_game_render::{
    hooks::Pipelines, FrameView, HookGpu, HookWork, Hooks, Needs, PostInputs, RenderError,
    RenderWorld, SceneCopy,
};
use exact_gpu::wgpu;
use glass_fixture_logic::Layer;

pub mod shaders {
    include!(concat!(env!("OUT_DIR"), "/shaders.rs"));
}

#[derive(Default)]
pub struct Glass {
    gpu: Pipelines<Passes>,
    needs: Needs,
    work: HookWork,
}

struct Passes {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    surface: wgpu::RenderPipeline,
    post: wgpu::RenderPipeline,
    zero: wgpu::TextureView,
    snapshot: Option<(u64, wgpu::BindGroup)>,
    grade: Option<(u64, wgpu::BindGroup)>,
}

impl Passes {
    fn new(gpu: &HookGpu<'_>, view: &FrameView<'_>) -> Self {
        use shaders::glass;
        let device = gpu.device;
        let shader = device.create_shader_module(glass::module());
        let layout = device.create_bind_group_layout(&glass::GROUP_0);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |entry, count, depth: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(glass::entry::VS),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    targets: &[Some(view.color_format.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: depth.then_some(wgpu::DepthStencilState {
                    format: view.depth_format,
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
                cache: gpu.pipeline_cache(),
            })
        };
        let zero = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("missing depth"),
                size: wgpu::Extent3d::default(),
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
            surface: make(glass::entry::SURFACE, view.sample_count, true),
            post: make(glass::entry::POST, 1, false),
            layout,
            zero,
            snapshot: None,
            grade: None,
        }
    }

    fn bind(&self, textures: [&wgpu::TextureView; 3]) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass inputs"),
            layout: &self.layout,
            entries: &[0, 1, 2].map(|binding| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(textures[binding as usize]),
            }),
        })
    }
}

impl Hooks for Glass {
    fn prepare(
        &mut self,
        gpu: &HookGpu<'_>,
        view: &FrameView<'_>,
        world: &RenderWorld<'_>,
    ) -> Result<(), RenderError> {
        self.gpu
            .update(gpu.device, view.time.shader_generation, || {
                self.work.pipelines += 2;
                self.work.textures += 1;
                Passes::new(gpu, view)
            });
        let effects = world.get::<Layer>("camera").unwrap().0;
        self.needs = Needs::NONE;
        if effects.glass {
            self.needs = Needs::SCENE_COPY;
        }
        if effects.grade {
            self.needs = self.needs | Needs::HDR_POST;
            if effects.depth {
                self.needs = self.needs | Needs::FINAL_DEPTH;
            }
        }
        if let Some(passes) = self.gpu.get_mut() {
            if !effects.glass {
                passes.snapshot = None;
            }
            if !effects.grade {
                passes.grade = None;
            }
        }
        Ok(())
    }

    fn needs(&self) -> Needs {
        if self.gpu.pending() {
            self.needs | Needs::PENDING
        } else {
            self.needs
        }
    }

    fn drawable(&self) -> bool {
        self.gpu.get().is_some()
    }

    fn error(&self) -> Option<&str> {
        self.gpu.error()
    }

    fn work(&self) -> Option<HookWork> {
        Some(self.work)
    }

    fn surface(
        &mut self,
        pass: &mut wgpu::RenderPass<'_>,
        scene: &SceneCopy<'_>,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        let gpu = self.gpu.get_mut().unwrap();
        let key = view.targets_generation;
        if gpu.snapshot.as_ref().is_none_or(|(g, _)| *g != key) {
            gpu.snapshot = Some((key, gpu.bind([scene.color, scene.depth, &gpu.zero])));
        }
        pass.set_pipeline(&gpu.surface);
        pass.set_bind_group(0, &gpu.snapshot.as_ref().unwrap().1, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    fn post(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &PostInputs<'_>,
        view: &FrameView<'_>,
    ) -> Result<(), RenderError> {
        let gpu = self.gpu.get_mut().unwrap();
        let key = view.targets_generation;
        if gpu.grade.as_ref().is_none_or(|(g, _)| *g != key) {
            let depth = inputs.depth.unwrap_or(&gpu.zero);
            let opaque = inputs.opaque_depth.unwrap_or(&gpu.zero);
            gpu.grade = Some((key, gpu.bind([inputs.input, depth, opaque])));
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("glass grade"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: inputs.output,
                resolve_target: None,
                depth_slice: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        pass.set_viewport(0., 0., view.pixels.0 as f32, view.pixels.1 as f32, 0., 1.);
        pass.set_pipeline(&gpu.post);
        pass.set_bind_group(0, &gpu.grade.as_ref().unwrap().1, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
