//! Optional retained attachments; the default renderer never constructs these.
//! @ref llp/1046.006.000-render-hooks.rfc.md#d3-optional-services-the-scene-copy
use super::{Needs, PostInputs, SceneCopy};
use crate::{
    buffers::{attachment, tone_binding, Targets},
    pipeline::Pipelines,
};
use exact_gpu::wgpu;

pub(crate) struct FrameBinding {
    pub layout: wgpu::BindGroupLayout,
    pub targets_generation: u64,
    pub bind: wgpu::BindGroup,
}
impl FrameBinding {
    pub fn new(device: &wgpu::Device, uniform: &wgpu::Buffer) -> Self {
        let mut entries = super::frame_interface::frame::GROUP_0.entries.to_vec();
        // The shared library has no entry point; each game chooses which stages read it.
        for entry in &mut entries {
            entry.visibility = wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE;
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game hook frame"),
            entries: &entries,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game hook frame"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            layout,
            bind,
            targets_generation: 0,
        }
    }
}

struct Depth {
    uniform: wgpu::Buffer,
    uploaded: Option<[u8; depth_interface::depth::DepthView::SIZE]>,
    bind: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

#[derive(Default)]
pub(crate) struct HookTargets {
    pub needs: Needs,
    // The surface finishes reading the snapshot before post writes its output.
    color: Option<wgpu::TextureView>,
    opaque_depth: Option<wgpu::TextureView>,
    final_depth: Option<wgpu::TextureView>,
    tone: Option<wgpu::BindGroup>,
    depth: Option<Depth>,
}
impl HookTargets {
    /// Keep only attachments still in use at this size. Count creations, including
    /// the first depth resolve pipeline, separately from resident storage.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        targets: &Targets,
        pipelines: &Pipelines,
        uniform: &wgpu::Buffer,
        needs: Needs,
    ) -> super::HookWork {
        self.needs = needs.attachments();
        let size = targets.size;
        let mut work = super::HookWork::default();
        let mut texture = |slot: &mut Option<wgpu::TextureView>, needed: bool, label, format| {
            if !needed {
                *slot = None;
            } else if slot.is_none() {
                work.textures += 1;
                *slot = Some(attachment(
                    device,
                    label,
                    size,
                    format,
                    1,
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                ));
            }
        };
        let scene = needs.contains(Needs::SCENE_COPY);
        let post = needs.contains(Needs::HDR_POST);
        let final_depth = needs.contains(Needs::FINAL_DEPTH);
        texture(
            &mut self.color,
            scene || post,
            "game snapshot or post HDR",
            wgpu::TextureFormat::Rgba16Float,
        );
        texture(
            &mut self.opaque_depth,
            scene,
            "game opaque depth",
            wgpu::TextureFormat::R32Float,
        );
        texture(
            &mut self.final_depth,
            final_depth,
            "game final depth",
            wgpu::TextureFormat::R32Float,
        );
        if !post {
            self.tone = None;
        } else if self.tone.is_none() {
            self.tone = Some(tone_binding(
                device,
                &pipelines.tone_layout,
                uniform,
                self.color.as_ref().unwrap(),
            ));
        }
        if !(scene || final_depth) {
            self.depth = None;
        } else if self.depth.is_none() {
            work.pipelines += 1;
            work.buffers += 1;
            self.depth = Some(Depth::new(device, targets, pipelines));
        }
        work
    }

    pub fn bytes_per_pixel(&self) -> u64 {
        u64::from(self.color.is_some()) * 8
            + u64::from(self.opaque_depth.is_some()) * 4
            + u64::from(self.final_depth.is_some()) * 4
    }

    pub fn scene(&self) -> Option<SceneCopy<'_>> {
        Some(SceneCopy {
            color: self.color.as_ref()?,
            depth: self.opaque_depth.as_ref()?,
        })
    }

    pub fn hdr(&self) -> Option<&wgpu::TextureView> {
        self.tone.as_ref()?;
        self.color.as_ref()
    }

    pub fn tone(&self) -> Option<&wgpu::BindGroup> {
        self.tone.as_ref()
    }

    pub fn post<'a>(&'a self, input: &'a wgpu::TextureView) -> Option<PostInputs<'a>> {
        Some(PostInputs {
            input,
            output: self.hdr()?,
            depth: self.final_depth.as_ref(),
            opaque_depth: self.opaque_depth.as_ref(),
        })
    }

    /// Both resolves use the same projection and viewport, including the viewmodel split.
    pub fn prepare_depth(
        &mut self,
        queue: &wgpu::Queue,
        frame: &crate::FrameInput<'_>,
        size: (u32, u32),
        split: f32,
    ) {
        let Some(depth) = &mut self.depth else { return };
        let bytes = depth_interface::depth::DepthView {
            inverse_projection: frame.proj.inverse().to_cols_array_2d(),
            viewport: [size.0 as f32, size.1 as f32, split, 0.],
        }
        .bytes();
        if depth.uploaded != Some(bytes) {
            queue.write_buffer(&depth.uniform, 0, &bytes);
            depth.uploaded = Some(bytes);
        }
    }

    pub fn resolve_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &crate::FrameInput<'_>,
        size: (u32, u32),
        opaque: bool,
    ) -> bool {
        let view = if opaque {
            &self.opaque_depth
        } else {
            &self.final_depth
        };
        let (Some(view), Some(depth)) = (view, &self.depth) else {
            return false;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(if opaque {
                "game opaque depth resolve"
            } else {
                "game final depth resolve"
            }),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::timing::writes(frame.timestamps, if opaque { 22 } else { 23 }),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        crate::renderer::viewport(&mut pass, size);
        pass.set_pipeline(&depth.pipeline);
        pass.set_bind_group(0, &depth.bind, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

impl Depth {
    fn new(device: &wgpu::Device, targets: &Targets, pipelines: &Pipelines) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("game depth resolve"),
            source: wgpu::ShaderSource::Wgsl(
                crate::pipeline::depth_source(
                    include_str!("../shaders/depth.wgsl"),
                    targets.samples,
                )
                .into(),
            ),
        });
        let mut entries = depth_interface::depth::GROUP_0.entries.to_vec();
        if let wgpu::BindingType::Texture {
            ref mut multisampled,
            ..
        } = entries[1].ty
        {
            *multisampled = targets.samples > 1;
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game sampled depth"),
            entries: &entries,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("game depth inverse projection"),
            size: depth_interface::depth::DepthView::SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game sampled MSAA depth"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&targets.depth),
                },
            ],
        });
        let pipeline = crate::pipeline::make_pipeline(
            device,
            pipelines.cache.handle.as_ref(),
            &shader,
            "game depth resolve",
            "vs",
            Some("fs"),
            &[Some(&layout)],
            &[],
            None,
            1,
            wgpu::TextureFormat::R32Float,
            None,
            &[],
            false,
            true,
        );
        Self {
            uniform,
            uploaded: None,
            bind,
            pipeline,
        }
    }
}

#[allow(dead_code)]
mod depth_interface {
    include!(concat!(env!("OUT_DIR"), "/depth_interface.rs"));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "targets_tests.rs"]
mod tests;
