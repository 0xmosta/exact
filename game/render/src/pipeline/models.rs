use super::{
    half_precision, model_sources, Pipelines, MODEL_DIRECT, MODEL_GENERAL, MODEL_LAYERED, PREPASS,
};
use exact_gpu::wgpu;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, OnceLock,
};

pub(crate) struct ModelPipelines {
    pub cache: Option<wgpu::PipelineCache>,
    pub material: wgpu::BindGroupLayout,
    pub instance: wgpu::BindGroupLayout,
    /// `MODEL_GENERAL` slots, on the heap: built on the stack they overflow a test thread's.
    pub forward: Arc<[OnceLock<wgpu::RenderPipeline>]>,
    /// By class; a layered class's 2048 above its unlayered twin's.
    pub fallback: Box<[OnceLock<wgpu::RenderPipeline>]>,
    created: Arc<AtomicU64>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) workers: super::workers::Specializations,
    pub camera_depth: [OnceLock<wgpu::RenderPipeline>; 16],
    pub shadow: [OnceLock<wgpu::RenderPipeline>; 8],
    shaders: [OnceLock<wgpu::ShaderModule>; 2],
    layouts: [wgpu::PipelineLayout; 3],
    /// Opaque depth programs have no fragment stage and so read no material:
    /// their layouts (camera depth, then shadow casting) take an empty group 2,
    /// bound once per pass, where the others take each draw's material.
    depth_layouts: [wgpu::PipelineLayout; 2],
    no_material: wgpu::BindGroup,
}

impl ModelPipelines {
    pub fn count(&self) -> usize {
        self.created.load(Ordering::Acquire) as usize
    }

    fn init<'a>(
        &self,
        slot: &'a OnceLock<wgpu::RenderPipeline>,
        make: impl FnOnce() -> wgpu::RenderPipeline,
    ) -> &'a wgpu::RenderPipeline {
        slot.get_or_init(|| {
            let pipeline = make();
            self.created.fetch_add(1, Ordering::Release);
            pipeline
        })
    }

    fn shader(
        &self,
        device: &wgpu::Device,
        shadow: bool,
        early: bool,
        half: bool,
    ) -> &wgpu::ShaderModule {
        self.shaders[usize::from(shadow)].get_or_init(|| {
            let source = model_sources(shadow, early);
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("game model shader"),
                source: wgpu::ShaderSource::Wgsl(
                    // The forward module shades; the shadow module only casts.
                    if !shadow && half {
                        half_precision(&source).into()
                    } else {
                        source.into()
                    },
                ),
            })
        })
    }
}

impl Pipelines {
    pub fn prepare_model(&mut self, device: &wgpu::Device) {
        self.models.get_or_insert_with(|| {
            let material = crate::model_pipeline::material_layout(device);
            let instance = crate::model_pipeline::instance_layout(device);
            let layout = |camera: &wgpu::BindGroupLayout, material| {
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("game model pipeline layout"),
                    bind_group_layouts: &[
                        Some(&self.scene_layout),
                        Some(camera),
                        Some(material),
                        Some(&instance),
                    ],
                    immediate_size: 0,
                })
            };
            let layouts = std::array::from_fn(|i| {
                layout(
                    if i < 2 {
                        &self.shadow_layout
                    } else {
                        &self.camera_layout
                    },
                    &material,
                )
            });
            let empty = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("game no material"),
                entries: &[],
            });
            let depth_layouts = [
                layout(&self.shadow_layout, &empty),
                layout(&self.camera_layout, &empty),
            ];
            let no_material = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("game no material"),
                layout: &empty,
                entries: &[],
            });
            ModelPipelines {
                cache: self.cache.handle.clone(),
                material,
                instance,
                forward: (0..MODEL_GENERAL).map(|_| OnceLock::new()).collect(),
                fallback: (0..4096).map(|_| OnceLock::new()).collect(),
                created: Arc::new(AtomicU64::new(0)),
                #[cfg(not(target_arch = "wasm32"))]
                workers: super::workers::Specializations::default(),
                camera_depth: std::array::from_fn(|_| OnceLock::new()),
                shadow: std::array::from_fn(|_| OnceLock::new()),
                shaders: std::array::from_fn(|_| OnceLock::new()),
                layouts,
                depth_layouts,
                no_material,
            }
        });
    }

    pub fn model_variant(
        &self,
        device: &wgpu::Device,
        key: usize,
        shadow: bool,
    ) -> &wgpu::RenderPipeline {
        let family = self.models.as_ref().unwrap();
        let make = |key, shadow| {
            let shader = family.shader(device, shadow, self.early, self.half);
            crate::model_pipeline::pipeline(
                device,
                self.cache.handle.as_ref(),
                shader,
                match (shadow, key & 32 != 0) {
                    (true, true) => &family.depth_layouts[1],
                    (true, false) => &family.layouts[2],
                    (false, _) => &family.layouts[0],
                },
                key,
                shadow,
                (self.samples, self.format),
                (self.early, key & PREPASS != 0, false, self.matte_models),
            )
        };
        if shadow {
            let index = usize::from(key & 4 != 0) + 2 * usize::from(key & 16 != 0);
            // Coverage is also the fallback for a later Opacity change. These
            // depth-only programs are small; no lighting cross-product exists.
            let coverage = family.init(&family.shadow[index], || make(key & !32, true));
            return if key & 32 == 0 {
                coverage
            } else {
                family.init(&family.shadow[index + 4], || make(key, true))
            };
        }
        let slot = &family.forward[key];
        if let Some(pipeline) = slot.get() {
            return pipeline;
        }
        let class = key & (4 | 8 | 16 | 64 | PREPASS | MODEL_DIRECT | MODEL_LAYERED);
        let fallback_index =
            |class: usize| class & 2047 | usize::from(class & MODEL_LAYERED != 0) << 11;
        #[cfg(target_arch = "wasm32")]
        let first = family.fallback[fallback_index(class)].get().is_none();
        // Uniform-driven opaque and coverage programs handle live settings.
        // The opaque fallback must retain early depth while a worker specializes it.
        let coverage = family.init(&family.fallback[fallback_index(class)], || {
            make(class | MODEL_GENERAL | 3, false)
        });
        let opaque = (class & 8 == 0).then(|| {
            family.init(&family.fallback[fallback_index(class | 32)], || {
                make(class | MODEL_GENERAL | 3 | 32, false)
            })
        });
        let fallback = if key & 32 != 0 {
            opaque.unwrap()
        } else {
            coverage
        };
        #[cfg(target_arch = "wasm32")]
        if first {
            return family.init(slot, || make(key, false));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let slots = family.forward.clone();
            let created = family.created.clone();
            let device = device.clone();
            let shader = family.shader(&device, false, self.early, self.half).clone();
            let layout = family.layouts[0].clone();
            let cache = self.cache.handle.clone();
            let (target, early) = ((self.samples, self.format), self.early);
            let matte = self.matte_models;
            family.workers.start(key, move || {
                slots[key].get_or_init(|| {
                    let pipeline = crate::model_pipeline::pipeline(
                        &device,
                        cache.as_ref(),
                        &shader,
                        &layout,
                        key,
                        false,
                        target,
                        (early, key & PREPASS != 0, false, matte),
                    );
                    created.fetch_add(1, Ordering::Release);
                    pipeline
                });
            });
        }
        fallback
    }

    /// Group 2 of an opaque model's depth program.
    pub fn no_material(&self) -> &wgpu::BindGroup {
        &self.models.as_ref().unwrap().no_material
    }

    pub fn model_camera_depth(&self, device: &wgpu::Device, key: usize) -> &wgpu::RenderPipeline {
        let family = self.models.as_ref().unwrap();
        let index = usize::from(key & 4 != 0)
            + 2 * usize::from(key & 16 != 0)
            + 4 * usize::from(key & 32 != 0)
            + 8 * usize::from(key & MODEL_DIRECT != 0);
        let make = |key: usize| {
            let shader = family.shader(device, false, self.early, self.half);
            crate::model_pipeline::pipeline(
                device,
                self.cache.handle.as_ref(),
                shader,
                if key & 32 != 0 {
                    &family.depth_layouts[0]
                } else {
                    &family.layouts[0]
                },
                key,
                false,
                (self.samples, self.format),
                (false, false, true, self.matte_models),
            )
        };
        let coverage = family.init(&family.camera_depth[index & !4], || make(key & !32));
        if key & 32 == 0 {
            coverage
        } else {
            family.init(&family.camera_depth[index], || make(key))
        }
    }
}
