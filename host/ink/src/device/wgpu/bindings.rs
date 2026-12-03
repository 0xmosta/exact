//! Cached `wgpu::BindGroup`s and tracked viewport uniform buffers.
use super::{failure, Format, Result, Texture};
use crate::device::texture_ids;
use crate::instance::{Bindings, TextureId};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex};

const MAX_CACHED_BIND_GROUPS: usize = 512;

#[derive(Default)]
pub(super) struct FxHasher(u64);

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        const K: u64 = 0x517cc1b727220a95;
        while bytes.len() >= 8 {
            let word = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
            self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(K);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let word = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64;
            self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(K);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(K);
        }
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517cc1b727220a95);
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(0x517cc1b727220a95);
    }
}

pub(super) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

pub(super) struct ViewportBuffer {
    pub(super) id: u64,
    pub(super) buffer: ::wgpu::Buffer,
    pub(super) size: [u32; 2],
}

pub(super) struct BindGroupCache {
    groups: FxMap<(u64, Bindings), ::wgpu::BindGroup>,
}

impl BindGroupCache {
    pub(super) fn new() -> Self {
        Self {
            groups: FxMap::default(),
        }
    }

    pub(super) fn prepare_frame(&mut self, incoming_batches: usize) {
        if self.groups.len().saturating_add(incoming_batches) > MAX_CACHED_BIND_GROUPS {
            self.groups.clear();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn ensure(
        &mut self,
        device: &::wgpu::Device,
        layout: &::wgpu::BindGroupLayout,
        sampler: &::wgpu::Sampler,
        repeat_sampler: &::wgpu::Sampler,
        white_alpha: &Texture,
        white_color: &Texture,
        textures: &FxMap<TextureId, Texture>,
        errors: &Arc<Mutex<Option<crate::device::Error>>>,
        viewport_id: u64,
        uniform: &::wgpu::Buffer,
        b: Bindings,
    ) -> Result<()> {
        let key = (viewport_id, b);
        if self.groups.contains_key(&key) {
            return Ok(());
        }
        let lookup = |id: TextureId| -> Result<&Texture> {
            failure(errors)?;
            textures
                .get(&id)
                .ok_or_else(|| crate::device::Error::Invalid(format!("unknown texture {}", id.0)))
        };
        let slot = |id: TextureId, format: Format| -> Result<&::wgpu::TextureView> {
            let texture = if id.0 == 0 {
                if format == Format::Alpha {
                    white_alpha
                } else {
                    white_color
                }
            } else {
                lookup(id)?
            };
            if texture.desc.format != format {
                return Err(crate::device::Error::Invalid("texture slot format".into()));
            }
            Ok(&texture.view)
        };
        let mask_view = if b.mask.0 != 0 {
            &lookup(b.mask)?.view
        } else {
            slot(b.mask, Format::Alpha)?
        };
        let entries = [
            ::wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            ::wgpu::BindGroupEntry {
                binding: 1,
                resource: ::wgpu::BindingResource::TextureView(slot(b.glyph, Format::Alpha)?),
            },
            ::wgpu::BindGroupEntry {
                binding: 2,
                resource: ::wgpu::BindingResource::TextureView(slot(b.color, Format::Rgba)?),
            },
            ::wgpu::BindGroupEntry {
                binding: 3,
                resource: ::wgpu::BindingResource::TextureView(slot(b.path, Format::Alpha)?),
            },
            ::wgpu::BindGroupEntry {
                binding: 4,
                resource: ::wgpu::BindingResource::TextureView(slot(b.ramp, Format::Rgba)?),
            },
            ::wgpu::BindGroupEntry {
                binding: 5,
                resource: ::wgpu::BindingResource::TextureView(slot(b.image, Format::Rgba)?),
            },
            ::wgpu::BindGroupEntry {
                binding: 6,
                resource: ::wgpu::BindingResource::Sampler(if b.repeat {
                    repeat_sampler
                } else {
                    sampler
                }),
            },
            ::wgpu::BindGroupEntry {
                binding: 7,
                resource: ::wgpu::BindingResource::TextureView(mask_view),
            },
            ::wgpu::BindGroupEntry {
                binding: 8,
                resource: ::wgpu::BindingResource::TextureView(slot(b.destination, Format::Rgba)?),
            },
        ];
        let group = device.create_bind_group(&::wgpu::BindGroupDescriptor {
            label: Some("ink"),
            layout,
            entries: &entries,
        });
        self.groups.insert(key, group);
        Ok(())
    }

    #[inline]
    pub(super) fn get(&self, viewport_id: u64, b: Bindings) -> &::wgpu::BindGroup {
        &self.groups[&(viewport_id, b)]
    }

    pub(super) fn retire_texture(&mut self, id: TextureId) {
        self.groups
            .retain(|(_, b), _| !texture_ids(*b).contains(&id));
    }

    pub(super) fn clear(&mut self) {
        self.groups.clear();
    }
}
