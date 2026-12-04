mod models;
mod shaders;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(not(target_arch = "wasm32"))]
mod workers;

pub(crate) use models::ModelPipelines;
pub(crate) use shaders::*;

use crate::Vertex;
use exact_gpu::wgpu;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, OnceLock,
};

/// Forward variant bits beyond shadowed (1), fogged (2), and mirrored (4);
/// [`Pipelines::forward_variant`] compiles each variant lazily on first use.
pub(crate) const LEAN: usize = 8;
pub(crate) const EARLY: usize = 16;
pub(crate) const DIRECT: usize = 32;
pub(crate) const UNIFORM: usize = 64;
pub(crate) const SINGLE_CASCADE: usize = 128;
pub(crate) const PCF_SOFT: usize = 256;
pub(crate) const PREPASS: usize = 512;
/// Model forward variant bits beyond the primitive ones they share (shadowed 1,
/// fogged 2, PCF-soft and prepass): double-sided 4, blended 8, mirrored 16,
/// opaque without coverage fading 32, untextured 64, one cascade 128, direct
/// (`MODEL_DIRECT`, tonemapped into the target's format) and layered.
pub(crate) const MODEL_DIRECT: usize = 1024;
/// A clearcoat or sheen (`model_pipeline::layered`): their lobes compile in.
pub(crate) const MODEL_LAYERED: usize = 8192;
/// A model build key's uniform-driven fallback, never an index.
pub(crate) const MODEL_GENERAL: usize = 16384;
pub(crate) const MODEL_BILINEAR: usize = 4096;
pub(crate) const BILINEAR: usize = 1024;
const PRIMITIVE_GENERAL: usize = 2048;
/// Fill or local lights are present; omitted light code frees fragment registers.
pub(crate) const MODEL_LIGHTS: usize = 2048;

pub(crate) struct Pipelines {
    pub cache: exact_gpu::PipelineCache,
    pub samples: u32,
    pub depth_prepass: bool,
    /// The device has SHADER_F16: forward modules shade in half precision.
    pub half: bool,
    pub matte_models: bool,
    pub models: Option<ModelPipelines>,
    variants: Arc<[OnceLock<wgpu::RenderPipeline>; 2048]>,
    primitive_fallback: [OnceLock<wgpu::RenderPipeline>; 16],
    #[cfg(not(target_arch = "wasm32"))]
    primitive_workers: workers::Specializations,
    camera_depth: [OnceLock<wgpu::RenderPipeline>; 8],
    shadow: [OnceLock<wgpu::RenderPipeline>; 2],
    sky: OnceLock<wgpu::RenderPipeline>,
    sky_direct: OnceLock<wgpu::RenderPipeline>,
    tone: [OnceLock<wgpu::RenderPipeline>; 2],
    bloom: [OnceLock<wgpu::RenderPipeline>; 2],
    /// The bright pass at an odd size: the reference's (`bright_reference`).
    bright: OnceLock<wgpu::RenderPipeline>,
    /// The bright pass in two at an even size: its taps on two half-size
    /// grids, then their weighed sum (bloom.wgsl `bright_split`, `bright_join`).
    bright_split: OnceLock<wgpu::RenderPipeline>,
    bright_join: OnceLock<wgpu::RenderPipeline>,
    pbr: OnceLock<wgpu::ShaderModule>,
    shadow_shader: OnceLock<wgpu::ShaderModule>,
    sky_shader: OnceLock<wgpu::ShaderModule>,
    tone_shader: OnceLock<wgpu::ShaderModule>,
    bloom_shader: OnceLock<wgpu::ShaderModule>,
    engine_created: Arc<AtomicU64>,
    format: wgpu::TextureFormat,
    /// The device forces early depth tests: the EARLY variants exist.
    pub early: bool,
    pub scene_layout: wgpu::BindGroupLayout,
    pub tone_layout: wgpu::BindGroupLayout,
    pub shadow_layout: wgpu::BindGroupLayout,
    pub camera_layout: wgpu::BindGroupLayout,
    pub bloom_layout: wgpu::BindGroupLayout,
    /// `bloom_layout` and the even corners' taps at binding 4.
    pub bloom_join_layout: wgpu::BindGroupLayout,
}

impl Pipelines {
    #[cfg(test)]
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_samples(device, format, 4)
    }
    #[cfg(test)]
    pub fn with_samples(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        Self::configured(device, format, samples, false)
    }
    pub fn configured(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        depth_prepass: bool,
    ) -> Self {
        let cache = exact_gpu::PipelineCache::new(device);
        let buffer = |binding, ty, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let uniform = buffer(
            0,
            wgpu::BufferBindingType::Uniform,
            wgpu::ShaderStages::VERTEX_FRAGMENT,
        );
        let storage = |binding, visibility| {
            buffer(
                binding,
                wgpu::BufferBindingType::Storage { read_only: true },
                visibility,
            )
        };
        let texture = |binding, sample_type, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding, kind| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(kind),
            count: None,
        };
        let layout = |label, entries: &[_]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let scene_layout = layout(
            "game scene",
            &[
                uniform,
                storage(1, wgpu::ShaderStages::VERTEX),
                storage(2, wgpu::ShaderStages::VERTEX),
                storage(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
                // Retained draws bind offset zero; culled draws bind their region.
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(5, wgpu::ShaderStages::VERTEX),
                // The environment's prefiltered radiance (ibl.wgsl).
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler(7, wgpu::SamplerBindingType::Filtering),
                // Clustered local lights (lights.wgsl).
                storage(8, wgpu::ShaderStages::FRAGMENT),
                // Per-slot screen-door fade (fade.wgsl `faded`).
                storage(9, wgpu::ShaderStages::FRAGMENT),
                // An authored environment map drawn as the visible sky (sky.wgsl).
                texture(
                    10,
                    wgpu::TextureSampleType::Float { filterable: true },
                    wgpu::TextureViewDimension::D2,
                ),
                sampler(11, wgpu::SamplerBindingType::Filtering),
            ],
        );
        let tone_layout = layout(
            "game tonemap",
            &[
                uniform,
                texture(
                    1,
                    wgpu::TextureSampleType::Float { filterable: false },
                    wgpu::TextureViewDimension::D2,
                ),
            ],
        );
        // Group 1 of every forward pipeline: sun cascades, the comparison
        // sampler, local light shadows (placeholders when absent) and the
        // sampler that gathers cascade texels for receiver-plane filtering.
        let shadow_layout = layout(
            "game shadow sample",
            &[
                texture(
                    0,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2Array,
                ),
                sampler(1, wgpu::SamplerBindingType::Comparison),
                texture(
                    2,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2Array,
                ),
                sampler(3, wgpu::SamplerBindingType::NonFiltering),
            ],
        );
        let camera_layout = layout("game cascade camera", &[uniform]);
        let bloom_layout = layout(
            "game bloom",
            &[
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ..uniform
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(16),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ..texture(
                        1,
                        wgpu::TextureSampleType::Float { filterable: true },
                        wgpu::TextureViewDimension::D2,
                    )
                },
                sampler(2, wgpu::SamplerBindingType::Filtering),
            ],
        );
        let bloom_join_layout = layout(
            "game bloom join",
            &[
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ..uniform
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(16),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ..texture(
                        1,
                        wgpu::TextureSampleType::Float { filterable: true },
                        wgpu::TextureViewDimension::D2,
                    )
                },
                sampler(2, wgpu::SamplerBindingType::Filtering),
                texture(
                    4,
                    wgpu::TextureSampleType::Float { filterable: true },
                    wgpu::TextureViewDimension::D2,
                ),
            ],
        );
        let early = device
            .features()
            .contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST);
        let half = device.features().contains(wgpu::Features::SHADER_F16);
        Self {
            cache,
            samples,
            depth_prepass,
            matte_models: false,
            models: None,
            variants: Arc::new(std::array::from_fn(|_| OnceLock::new())),
            primitive_fallback: std::array::from_fn(|_| OnceLock::new()),
            #[cfg(not(target_arch = "wasm32"))]
            primitive_workers: workers::Specializations::default(),
            camera_depth: std::array::from_fn(|_| OnceLock::new()),
            shadow: std::array::from_fn(|_| OnceLock::new()),
            sky: OnceLock::new(),
            sky_direct: OnceLock::new(),
            tone: std::array::from_fn(|_| OnceLock::new()),
            bloom: std::array::from_fn(|_| OnceLock::new()),
            bright: OnceLock::new(),
            bright_split: OnceLock::new(),
            bright_join: OnceLock::new(),
            pbr: OnceLock::new(),
            shadow_shader: OnceLock::new(),
            sky_shader: OnceLock::new(),
            tone_shader: OnceLock::new(),
            bloom_shader: OnceLock::new(),
            engine_created: Arc::new(AtomicU64::new(0)),
            format,
            early,
            half,
            scene_layout,
            tone_layout,
            shadow_layout,
            camera_layout,
            bloom_layout,
            bloom_join_layout,
        }
    }

    pub fn reap_specializations(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.primitive_workers.reap(false);
            if let Some(models) = &self.models {
                models.workers.reap(false);
            }
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub fn wait_specializations(&self) {
        self.primitive_workers.reap(true);
        if let Some(models) = &self.models {
            models.workers.reap(true);
        }
    }

    #[cfg(test)]
    pub fn wait_forward(&self, key: usize) {
        self.variants[key].wait();
    }

    /// The output format direct frames draw in.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Non-model engine pipelines compiled so far by this `Pipelines` instance.
    pub fn engine_pipeline_count(&self) -> u64 {
        self.engine_created.load(Ordering::Acquire)
    }

    fn init_engine<'a>(
        &self,
        slot: &'a OnceLock<wgpu::RenderPipeline>,
        make: impl FnOnce() -> wgpu::RenderPipeline,
    ) -> &'a wgpu::RenderPipeline {
        slot.get_or_init(|| {
            let pipeline = make();
            self.engine_created.fetch_add(1, Ordering::Release);
            pipeline
        })
    }

    fn pbr_shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.pbr.get_or_init(|| {
            let source = primitive_forward_source(self.early);
            let source = if self.half {
                half_precision(&source)
            } else {
                source
            };
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("game PBR"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        })
    }

    fn shadow_shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.shadow_shader.get_or_init(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("game shadow"),
                source: wgpu::ShaderSource::Wgsl(shadow_source().into()),
            })
        })
    }

    fn sky_shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.sky_shader.get_or_init(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("game sky"),
                source: wgpu::ShaderSource::Wgsl(sky_source().into()),
            })
        })
    }

    fn tone_shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.tone_shader.get_or_init(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("game ACES"),
                source: wgpu::ShaderSource::Wgsl(tone_source().into()),
            })
        })
    }

    fn bloom_shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.bloom_shader.get_or_init(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("game bloom"),
                source: wgpu::ShaderSource::Wgsl(bloom_source().into()),
            })
        })
    }

    /// Forward variant `key`: shadowed (1), fogged (2), mirrored (4), lean (no
    /// fill or local lights, no grid material), early (depth tested before shading), direct
    /// (tonemapped into the target's format) and uniform (a one-colour sky's
    /// irradiance). Every variant compiles lazily on first use.
    pub fn forward_variant(&self, device: &wgpu::Device, key: usize) -> &wgpu::RenderPipeline {
        let slot = &self.variants[key];
        if let Some(pipeline) = slot.get() {
            return pipeline;
        }
        let class = key & (4 | DIRECT | PREPASS);
        let index = 2
            * (usize::from(class & 4 != 0)
                + 2 * usize::from(class & DIRECT != 0)
                + 4 * usize::from(class & PREPASS != 0));
        let device_owned = device.clone();
        let cache = self.cache.handle.clone();
        let shader = self.pbr_shader(device).clone();
        let scene_layout = self.scene_layout.clone();
        let shadow_layout = self.shadow_layout.clone();
        let (samples, format, supports_early) = (self.samples, self.format, self.early);
        let build = move |key| {
            let general = key & PRIMITIVE_GENERAL != 0;
            let early = key & EARLY != 0;
            assert!(
                !early || supports_early,
                "early forward variant without the device feature"
            );
            let entry = match (key & 1 != 0, early) {
                (false, false) => "fs",
                (true, false) => "fs_shadow",
                (false, true) => "fs_early",
                (true, true) => "fs_shadow_early",
            };
            let flag = |bit| if key & bit != 0 { 1.0 } else { 0.0 };
            let direct = key & DIRECT != 0;
            make_pipeline(
                &device_owned,
                cache.as_ref(),
                &shader,
                "game forward",
                "vs",
                Some(entry),
                &[Some(&scene_layout), Some(&shadow_layout)],
                &vertex_layout(),
                scene_depth(
                    true,
                    if key & PREPASS != 0 {
                        wgpu::CompareFunction::Equal
                    } else {
                        wgpu::CompareFunction::Less
                    },
                    Default::default(),
                ),
                samples,
                if direct {
                    format
                } else {
                    wgpu::TextureFormat::Rgba16Float
                },
                None,
                &[
                    ("FOG", flag(2)),
                    ("DEPTH_PREPASS", flag(PREPASS)),
                    ("FADES", 1.0 - flag(EARLY)),
                    ("LIGHTS", 1.0 - flag(LEAN)),
                    ("GRID", 1.0 - flag(LEAN)),
                    ("DIRECT", flag(DIRECT)),
                    ("UNIFORM_AMBIENT", flag(UNIFORM)),
                    ("SINGLE_CASCADE", flag(SINGLE_CASCADE)),
                    (
                        "SHADOW_FILTER",
                        if general {
                            2.
                        } else if key & BILINEAR != 0 {
                            3.
                        } else {
                            flag(PCF_SOFT)
                        },
                    ),
                    ("ENCODE_SRGB", if format.is_srgb() { 0.0 } else { 1.0 }),
                ],
                key & 4 != 0,
                true,
            )
        };
        #[cfg(target_arch = "wasm32")]
        let first = self.primitive_fallback[index].get().is_none();
        let coverage = self.init_engine(&self.primitive_fallback[index], || {
            build(class | PRIMITIVE_GENERAL | 3)
        });
        let opaque = self.early.then(|| {
            self.init_engine(&self.primitive_fallback[index + 1], || {
                build(class | PRIMITIVE_GENERAL | 3 | EARLY)
            })
        });
        let fallback = if key & EARLY != 0 {
            opaque.unwrap()
        } else {
            coverage
        };
        #[cfg(target_arch = "wasm32")]
        if first || key < 8 {
            return self.init_engine(slot, || build(key));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let slots = self.variants.clone();
            let created = self.engine_created.clone();
            self.primitive_workers.start(key, move || {
                slots[key].get_or_init(|| {
                    let pipeline = build(key);
                    created.fetch_add(1, Ordering::Release);
                    pipeline
                });
            });
        }
        fallback
    }

    pub fn camera_depth(
        &self,
        device: &wgpu::Device,
        mirrored: bool,
        fading: bool,
        direct: bool,
    ) -> &wgpu::RenderPipeline {
        let index = usize::from(mirrored) + 2 * usize::from(fading) + 4 * usize::from(direct);
        self.init_engine(&self.camera_depth[index], || {
            make_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.pbr_shader(device),
                "camera depth",
                // Without fading, position only; `fs_depth` reads the slot.
                if fading { "vs" } else { "vs_depth" },
                (fading || direct).then_some(if fading {
                    "fs_depth"
                } else {
                    "camera_depth_empty"
                }),
                &[Some(&self.scene_layout), Some(&self.shadow_layout)],
                &vertex_layout(),
                scene_depth(true, wgpu::CompareFunction::Less, Default::default()),
                self.samples,
                if direct {
                    self.format
                } else {
                    wgpu::TextureFormat::Depth32Float
                },
                None,
                &[],
                mirrored,
                false,
            )
        })
    }

    /// Depth-only primitive shadow caster, with a fragment stage that drops
    /// Opacity-faded texels so primitive shadows dither and vanish with them.
    pub fn shadow(&self, device: &wgpu::Device, mirrored: bool) -> &wgpu::RenderPipeline {
        self.init_engine(&self.shadow[usize::from(mirrored)], || {
            let shader = self.shadow_shader(device);
            let vertex_layout = vertex_layout();
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("game shadow"),
                bind_group_layouts: &[Some(&self.scene_layout), Some(&self.camera_layout)],
                immediate_size: 0,
            });
            crate::perf::pipeline(|| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("game shadow"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: shader,
                        entry_point: Some("vs_shadow"),
                        buffers: &vertex_layout,
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some("fs_shadow"),
                        targets: &[],
                        compilation_options: Default::default(),
                    }),
                    primitive: wgpu::PrimitiveState {
                        front_face: if mirrored {
                            wgpu::FrontFace::Cw
                        } else {
                            wgpu::FrontFace::Ccw
                        },
                        cull_mode: Some(wgpu::Face::Back),
                        ..Default::default()
                    },
                    depth_stencil: scene_depth(
                        true,
                        wgpu::CompareFunction::Less,
                        Default::default(),
                    ),
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: self.cache.handle.as_ref(),
                })
            })
        })
    }

    /// The sky into the HDR target.
    pub fn sky(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.init_engine(&self.sky, || {
            sky_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.sky_shader(device),
                &self.scene_layout,
                None,
                self.samples,
            )
        })
    }

    /// The sky tonemapped into the target, for direct frames.
    pub fn sky_direct(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.init_engine(&self.sky_direct, || {
            sky_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.sky_shader(device),
                &self.scene_layout,
                Some(self.format),
                self.samples,
            )
        })
    }

    /// ACES tonemap into the output format, with or without bloom.
    pub fn tone(&self, device: &wgpu::Device, bloom: bool) -> &wgpu::RenderPipeline {
        let i = usize::from(bloom);
        self.init_engine(&self.tone[i], || {
            let layouts = [Some(&self.tone_layout), Some(&self.bloom_layout)];
            make_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.tone_shader(device),
                "game ACES",
                "vs",
                Some(if bloom { "fs_bloom" } else { "fs" }),
                &layouts[..i + 1],
                &[],
                None,
                1,
                self.format,
                None,
                &[("ENCODE_SRGB", if self.format.is_srgb() { 0.0 } else { 1.0 })],
                false,
                true,
            )
        })
    }

    /// Bloom downsample (`up == false`) or additive upsample (`up == true`).
    pub fn bloom(&self, device: &wgpu::Device, up: bool) -> &wgpu::RenderPipeline {
        let i = usize::from(up);
        self.init_engine(&self.bloom[i], || {
            let additive = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            make_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.bloom_shader(device),
                "game bloom",
                "vs",
                Some(["down", "up"][i]),
                &[Some(&self.bloom_layout)],
                &[],
                None,
                1,
                wgpu::TextureFormat::Rgba16Float,
                up.then_some(wgpu::BlendState {
                    color: additive,
                    alpha: additive,
                }),
                &[],
                false,
                true,
            )
        })
    }

    /// Odd-size bright pass (`bright_reference`).
    pub fn bright(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.init_engine(&self.bright, || {
            make_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.bloom_shader(device),
                "game bloom bright",
                "vs",
                Some("bright_reference"),
                &[Some(&self.bloom_layout)],
                &[],
                None,
                1,
                wgpu::TextureFormat::Rgba16Float,
                None,
                &[],
                false,
                true,
            )
        })
    }

    /// Even-size bright split pass (`bright_split`).
    pub fn bright_split(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.init_engine(&self.bright_split, || {
            let shader = self.bloom_shader(device);
            let split_target = Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            });
            crate::perf::pipeline(|| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("game bloom bright split"),
                    layout: Some(
                        &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                            label: Some("game bloom bright split"),
                            bind_group_layouts: &[Some(&self.bloom_layout)],
                            immediate_size: 0,
                        }),
                    ),
                    vertex: wgpu::VertexState {
                        module: shader,
                        entry_point: Some("vs"),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some("bright_split"),
                        targets: &[split_target.clone(), split_target],
                        compilation_options: Default::default(),
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: self.cache.handle.as_ref(),
                })
            })
        })
    }

    /// Even-size bright join pass (`bright_join`).
    pub fn bright_join(&self, device: &wgpu::Device) -> &wgpu::RenderPipeline {
        self.init_engine(&self.bright_join, || {
            make_pipeline(
                device,
                self.cache.handle.as_ref(),
                self.bloom_shader(device),
                "game bloom bright join",
                "vs",
                Some("bright_join"),
                &[Some(&self.bloom_join_layout)],
                &[],
                None,
                1,
                wgpu::TextureFormat::Rgba16Float,
                None,
                &[],
                false,
                true,
            )
        })
    }
}

pub(crate) fn vertex_layout() -> [Option<wgpu::VertexBufferLayout<'static>>; 1] {
    const ATTRIBUTES: [wgpu::VertexAttribute; 4] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4];
    [Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    })]
}

pub(crate) fn scene_depth(
    write: bool,
    compare: wgpu::CompareFunction,
    bias: wgpu::DepthBiasState,
) -> Option<wgpu::DepthStencilState> {
    Some(wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth32Float,
        depth_write_enabled: Some(write),
        depth_compare: Some(compare),
        stencil: Default::default(),
        bias,
    })
}

/// The sky into the HDR target, or tonemapped into `direct`'s format.
fn sky_pipeline(
    device: &wgpu::Device,
    cache: Option<&wgpu::PipelineCache>,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    direct: Option<wgpu::TextureFormat>,
    samples: u32,
) -> wgpu::RenderPipeline {
    make_pipeline(
        device,
        cache,
        module,
        "game sky",
        "sky_vs",
        Some("sky_fs"),
        &[Some(layout)],
        &[],
        scene_depth(false, wgpu::CompareFunction::LessEqual, Default::default()),
        samples,
        direct.unwrap_or(wgpu::TextureFormat::Rgba16Float),
        None,
        &match direct {
            Some(format) => vec![
                ("DIRECT", 1.0),
                ("ENCODE_SRGB", if format.is_srgb() { 0.0 } else { 1.0 }),
            ],
            None => vec![],
        },
        false,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn make_pipeline(
    device: &wgpu::Device,
    cache: Option<&wgpu::PipelineCache>,
    shader: &wgpu::ShaderModule,
    label: &str,
    vs: &str,
    fs: Option<&str>,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    depth_stencil: Option<wgpu::DepthStencilState>,
    samples: u32,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    constants: &[(&str, f64)],
    mirrored: bool,
    color_write: bool,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: layouts,
        immediate_size: 0,
    });
    let targets = [Some(wgpu::ColorTargetState {
        format,
        blend,
        write_mask: if color_write {
            wgpu::ColorWrites::ALL
        } else {
            wgpu::ColorWrites::empty()
        },
    })];
    crate::perf::pipeline(|| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(vs),
                buffers,
                compilation_options: Default::default(),
            },
            fragment: fs.map(|entry| wgpu::FragmentState {
                module: shader,
                entry_point: Some(entry),
                targets: if format == wgpu::TextureFormat::Depth32Float {
                    &[]
                } else {
                    &targets
                },
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
            }),
            primitive: wgpu::PrimitiveState {
                front_face: if mirrored {
                    wgpu::FrontFace::Cw
                } else {
                    wgpu::FrontFace::Ccw
                },
                cull_mode: if buffers.is_empty() {
                    None
                } else {
                    Some(wgpu::Face::Back)
                },
                ..Default::default()
            },
            depth_stencil,
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview_mask: None,
            cache,
        })
    })
}
