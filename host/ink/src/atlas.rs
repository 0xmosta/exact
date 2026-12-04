//! Shelf pages stay valid while a frame or kept row references them. @ref LLP 1149 D4, D8.
use crate::device::{Device, Error, Format, Result, Submission, TextureDesc};
use crate::instance::TextureId;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
mod upload;
use upload::PagePixels;

#[derive(Default)]
pub(crate) struct FxHasher(u64);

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
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(0x517cc1b727220a95);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517cc1b727220a95);
    }
}

pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub texture: TextureId,
    pub uv: [f32; 4],
    pub row: u32,
}

struct Page {
    id: TextureId,
    x: u32,
    y: u32,
    shelf: u32,
    used: u64,
    upload: Submission,
}

pub struct Atlas {
    size: [u32; 2],
    format: Format,
    padding: u32,
    ceiling: usize,
    frame: u64,
    evictions: u64,
    pages: Vec<Page>,
    entries: FxMap<Vec<u32>, Entry>,
    overflow: Vec<TextureId>,
    overflow_sizes: FxMap<TextureId, u64>,
    large_used: FxMap<TextureId, u64>,
    pins: FxMap<TextureId, usize>,
    stats: Stats,
    pixels: Option<FxMap<TextureId, PagePixels>>,
    dirty_pages: Vec<TextureId>,
    shadow_bytes: u64,
    last_completed: Submission,
    #[cfg(test)]
    pub(crate) dirty_page_visits: [u64; 2],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub entries: usize,
    /// Normal GPU pages plus all retained CPU page shadows; overflow GPU
    /// storage is reported separately in `overflow_bytes`.
    pub bytes: u64,
    pub misses: u64,
    pub hits: u64,
    /// Bytes sent this frame: dirty rectangles at flush for batched glyph
    /// atlases, padded entries at insertion for serial path/ramp atlases.
    /// Excludes device staging alignment; rectangle gaps may include old pixels.
    pub uploaded_bytes: u64,
    pub overflow_bytes: u64,
    pub overflow_textures: usize,
    pub pinned_textures: usize,
}

impl Atlas {
    pub fn glyphs() -> Self {
        Self::new([512, 512], Format::Alpha, 1, 16).batched()
    }

    pub fn colors() -> Self {
        Self::new([256, 256], Format::Rgba, 1, 16).batched()
    }

    pub fn stats(&self) -> Stats {
        Stats {
            entries: self.entries.len(),
            bytes: self.pages.len() as u64
                * u64::from(self.size[0])
                * u64::from(self.size[1])
                * u64::from(self.format.channels())
                + self.shadow_bytes,
            overflow_textures: self.overflow.len(),
            pinned_textures: self.pins.len(),
            overflow_bytes: self.overflow_sizes.values().sum(),
            ..self.stats
        }
    }

    pub fn contains(&self, key: &[u32]) -> bool {
        self.entries.contains_key(key)
    }

    #[inline]
    pub(crate) fn evictions(&self) -> u64 {
        self.evictions
    }

    #[inline]
    pub(crate) fn record_hit(&mut self, texture: TextureId) {
        self.stats.hits += 1;
        self.touch(texture);
    }

    #[inline]
    pub(crate) fn record_miss(&mut self) {
        self.stats.misses += 1;
    }

    pub fn paths() -> Self {
        Self::new([512, 512], Format::Alpha, 1, 16)
    }

    pub fn ramps() -> Self {
        Self::new([256, 64], Format::Rgba, 0, 16)
    }

    /// The usable extent after reserving the filtering border.
    pub fn max_entry_dimension(&self, device: &impl Device) -> u32 {
        device
            .max_texture_dimension()
            .saturating_sub(2 * self.padding)
    }

    pub(crate) fn new(size: [u32; 2], format: Format, padding: u32, ceiling: usize) -> Self {
        Self {
            size,
            format,
            padding,
            ceiling,
            frame: 0,
            evictions: 0,
            pages: Vec::new(),
            entries: FxMap::default(),
            overflow: Vec::new(),
            overflow_sizes: FxMap::default(),
            large_used: FxMap::default(),
            pins: FxMap::default(),
            stats: Stats::default(),
            pixels: None,
            dirty_pages: Vec::new(),
            shadow_bytes: 0,
            last_completed: Submission(0),
            #[cfg(test)]
            dirty_page_visits: [0; 2],
        }
    }

    pub fn begin(&mut self, device: &mut impl Device) -> Result<()> {
        self.frame += 1;
        self.stats = Stats::default();
        let retired: Vec<_> = self
            .overflow
            .extract_if(.., |id| {
                !self.pins.contains_key(id)
                    && !self
                        .pixels
                        .as_ref()
                        .and_then(|p| p.get(id))
                        .is_some_and(|p| p.dirty())
                    && self
                        .large_used
                        .get(id)
                        .is_none_or(|used| self.frame.saturating_sub(*used) > 120)
            })
            .collect();
        for id in retired {
            self.overflow_sizes.remove(&id);
            if let Some(pixels) = &mut self.pixels {
                if let Some(page) = pixels.remove(&id) {
                    self.shadow_bytes -= page.len() as u64;
                }
            }
            self.large_used.remove(&id);
            let before = self.entries.len();
            self.entries.retain(|_, e| e.texture != id);
            if self.entries.len() != before {
                self.evictions += 1;
            }
            device.retire_texture(id)?;
        }
        Ok(())
    }

    /// Page-level pinning also protects neighbouring entries from page eviction.
    pub fn pin(&mut self, texture: TextureId) {
        if self.pages.iter().any(|p| p.id == texture) || self.overflow.contains(&texture) {
            *self.pins.entry(texture).or_default() += 1;
        }
    }

    pub fn unpin(&mut self, texture: TextureId) {
        if let Some(count) = self.pins.get_mut(&texture) {
            *count -= 1;
            if *count == 0 {
                self.pins.remove(&texture);
            }
        }
    }

    #[inline]
    pub fn touch(&mut self, texture: TextureId) {
        if !self.large_used.is_empty() {
            if let Some(used) = self.large_used.get_mut(&texture) {
                *used = self.frame;
                return;
            }
        }
        if let Some(page) = self.pages.iter_mut().find(|p| p.id == texture) {
            page.used = self.frame;
        }
    }

    pub fn get(&mut self, key: &[u32]) -> Option<Entry> {
        let Some(&entry) = self.entries.get(key) else {
            self.stats.misses += 1;
            return None;
        };
        self.stats.hits += 1;
        self.touch(entry.texture);
        Some(entry)
    }

    pub fn insert(
        &mut self,
        device: &mut impl Device,
        key: Vec<u32>,
        size: [u32; 2],
        pixels: &[u8],
    ) -> Result<Entry> {
        if size.iter().any(|s| *s > self.max_entry_dimension(device)) {
            return Err(Error::Invalid(
                "atlas entry exceeds device texture limit".into(),
            ));
        }
        let channels = self.format.channels() as usize;
        if size.contains(&0) || pixels.len() != size[0] as usize * size[1] as usize * channels {
            return Err(Error::Invalid("atlas entry length".into()));
        }
        // Inline bitmasks cover up to 64 pages (ceiling is 16) with zero heap allocation.
        // Only poll `device.completed()` when some page has a draw newer than `last_completed`.
        let mut busy_mask = 0u64;
        let mut ordered_mask = 0u64;
        let mut busy_extra = Vec::new();
        let mut ordered_extra = Vec::new();
        let mut completed = self.last_completed;
        let mut polled = false;
        for (i, p) in self.pages.iter().enumerate() {
            let mut last = device.last_use(p.id)?;
            // The device orders consecutive uploads; only an unfinished draw
            // prevents appending to the page. @ref LLP 1149 D11, S2.5.
            if last > completed && last != p.upload {
                if !polled {
                    completed = device.completed()?;
                    self.last_completed = completed;
                    polled = true;
                    last = device.last_use(p.id)?;
                }
                if last > completed && last != p.upload {
                    if i < 64 {
                        busy_mask |= 1u64 << i;
                    } else {
                        busy_extra.push(p.id);
                    }
                    if device.orders_upload(p.id)? {
                        if i < 64 {
                            ordered_mask |= 1u64 << i;
                        } else {
                            ordered_extra.push(p.id);
                        }
                    }
                }
            }
        }
        let is_busy = |i: usize, id: TextureId| {
            if i < 64 {
                busy_mask & (1u64 << i) != 0
            } else {
                busy_extra.contains(&id)
            }
        };
        let is_ordered = |i: usize, id: TextureId| {
            if i < 64 {
                ordered_mask & (1u64 << i) != 0
            } else {
                ordered_extra.contains(&id)
            }
        };
        let padded = size.map(|s| s + 2 * self.padding);
        let mut slot = None;
        if padded[0] <= self.size[0] && padded[1] <= self.size[1] {
            for (i, page) in self.pages.iter_mut().enumerate() {
                if is_busy(i, page.id) && !is_ordered(i, page.id) {
                    continue;
                }
                if let Some(origin) = place(page, self.size, padded) {
                    slot = Some((page.id, origin));
                    page.used = self.frame;
                    break;
                }
            }
            if slot.is_none() {
                let oldest = self
                    .pages
                    .iter()
                    .enumerate()
                    .filter(|(i, p)| {
                        p.used != self.frame
                            // A geometry-only walk can leave this page pending.
                            && !self.dirty_pages.contains(&p.id)
                            && !self.pins.contains_key(&p.id)
                            && !is_busy(*i, p.id)
                    })
                    .min_by_key(|(_, p)| p.used)
                    .map(|(i, _)| i);
                if self.pages.len() < self.ceiling || oldest.is_some() {
                    let mut page = if self.pages.len() < self.ceiling {
                        let id = device.create_texture(TextureDesc {
                            width: self.size[0],
                            height: self.size[1],
                            format: self.format,
                            mipmapped: false,
                        })?;
                        Page {
                            id,
                            x: 0,
                            y: 0,
                            shelf: 0,
                            used: self.frame,
                            upload: Submission(0),
                        }
                    } else {
                        let old = self.pages.swap_remove(oldest.unwrap());
                        let before = self.entries.len();
                        self.entries.retain(|_, e| e.texture != old.id);
                        if self.entries.len() != before {
                            self.evictions += 1;
                        }
                        Page {
                            x: 0,
                            y: 0,
                            shelf: 0,
                            used: self.frame,
                            ..old
                        }
                    };
                    slot = Some((page.id, place(&mut page, self.size, padded).unwrap()));
                    self.pages.push(page);
                }
            }
        }
        let (texture, origin, extent) = if let Some((id, origin)) = slot {
            (id, origin, self.size)
        } else {
            let id = device.create_texture(TextureDesc {
                width: padded[0],
                height: padded[1],
                format: self.format,
                mipmapped: false,
            })?;
            self.overflow.push(id);
            if padded[0] > self.size[0] || padded[1] > self.size[1] {
                self.large_used.insert(id, self.frame);
            }
            self.overflow_sizes.insert(
                id,
                u64::from(padded[0]) * u64::from(padded[1]) * u64::from(self.format.channels()),
            );
            (id, [0, 0], padded)
        };
        if let Some(pages) = &mut self.pixels {
            let page = pages.entry(texture).or_insert_with(|| {
                let page = PagePixels::new(extent, channels);
                self.shadow_bytes += page.len() as u64;
                page
            });
            if !page.dirty() {
                self.dirty_pages.push(texture);
            }
            page.write_padded(origin, size, self.padding, pixels);
        } else {
            let upload_len = padded[0] as usize * padded[1] as usize * channels;
            let submitted = if self.padding == 0 {
                device.upload_texture(texture, origin, padded, pixels)?
            } else if upload_len <= 4096 {
                let mut stack = [0u8; 4096];
                let upload = &mut stack[..upload_len];
                for (y, row) in pixels.chunks_exact(size[0] as usize * channels).enumerate() {
                    let start = ((y + self.padding as usize) * padded[0] as usize
                        + self.padding as usize)
                        * channels;
                    upload[start..start + row.len()].copy_from_slice(row);
                }
                device.upload_texture(texture, origin, padded, upload)?
            } else {
                let mut upload = vec![0; upload_len];
                for (y, row) in pixels.chunks_exact(size[0] as usize * channels).enumerate() {
                    let start = ((y + self.padding as usize) * padded[0] as usize
                        + self.padding as usize)
                        * channels;
                    upload[start..start + row.len()].copy_from_slice(row);
                }
                device.upload_texture(texture, origin, padded, &upload)?
            };
            if let Some(page) = self.pages.iter_mut().find(|p| p.id == texture) {
                page.upload = submitted;
            }
            self.stats.uploaded_bytes += upload_len as u64;
        }
        let entry = Entry {
            texture,
            uv: [
                (origin[0] + self.padding) as f32 / extent[0] as f32,
                (origin[1] + self.padding) as f32 / extent[1] as f32,
                size[0] as f32 / extent[0] as f32,
                size[1] as f32 / extent[1] as f32,
            ],
            row: origin[1] + self.padding,
        };
        self.entries.insert(key, entry);
        Ok(entry)
    }
}

fn place(page: &mut Page, extent: [u32; 2], size: [u32; 2]) -> Option<[u32; 2]> {
    let (mut x, mut y, mut shelf) = (page.x, page.y, page.shelf);
    if x + size[0] > extent[0] {
        x = 0;
        y += shelf;
        shelf = 0;
    }
    if y + size[1] > extent[1] {
        return None;
    }
    page.x = x + size[0];
    page.y = y;
    page.shelf = shelf.max(size[1]);
    Some([x, y])
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::device::Error;
    use crate::instance::Bindings;
    use crate::{Brush, Encoder, Instance, Kind, Wgpu};

    #[test]
    fn kept_references_pin_pages_and_overflow_until_released() {
        let mut device = Wgpu::new().expect("native adapter");
        let mut atlas = Atlas::new([4, 4], Format::Alpha, 0, 1);
        atlas.begin(&mut device).unwrap();
        let kept = atlas
            .insert(&mut device, vec![1], [4, 4], &[73; 16])
            .unwrap();
        atlas.pin(kept.texture);
        atlas.pin(kept.texture);
        atlas.unpin(kept.texture);
        atlas.begin(&mut device).unwrap();
        let spill = atlas
            .insert(&mut device, vec![2], [4, 4], &[181; 16])
            .unwrap();
        assert_ne!(kept.texture, spill.texture);
        atlas.pin(spill.texture);
        atlas.begin(&mut device).unwrap();
        assert!(atlas.contains(&[1]) && atlas.contains(&[2]));
        assert_eq!(atlas.stats().pinned_textures, 2);
        assert_eq!(atlas.stats().overflow_bytes, 16);
        let mut encoder = Encoder::new(2, 1);
        for (x, entry) in [kept, spill].into_iter().enumerate() {
            let mut i = Instance::new(Kind::Coverage, Brush::Solid, [x as f32, 0., 1., 1.]);
            i.uv = entry.uv;
            encoder
                .push(
                    i,
                    Bindings {
                        path: entry.texture,
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let target = device.create_target(2, 1).unwrap();
        device
            .render(&encoder.finish(), target, Some([0.; 4]))
            .unwrap();
        assert_eq!(
            device.readback(target).unwrap(),
            [73, 73, 73, 73, 181, 181, 181, 181]
        );
        atlas.unpin(kept.texture);
        atlas.unpin(spill.texture);
        atlas.begin(&mut device).unwrap();
        let replacement = atlas
            .insert(&mut device, vec![3], [4, 4], &[255; 16])
            .unwrap();
        assert_eq!(replacement.texture, kept.texture);
        assert!(!atlas.contains(&[1]) && !atlas.contains(&[2]));
        assert_eq!(atlas.stats().overflow_textures, 0);
    }

    #[test]
    fn pixels_that_do_not_fill_the_entry_exactly_are_refused() {
        let mut device = Wgpu::new().expect("native adapter");
        for mut atlas in [Atlas::paths(), Atlas::glyphs(), Atlas::ramps()] {
            let channels = atlas.format.channels() as usize;
            atlas.begin(&mut device).unwrap();
            // Short of a row, two rows over, and no columns at all.
            for (key, size, length) in [(1, [4, 4], 12), (2, [4, 4], 24), (3, [0, 4], 0)] {
                let pixels = vec![255; length * channels];
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    atlas
                        .insert(&mut device, vec![key], size, &pixels)
                        .map(|_| ())
                }));
                assert!(
                    matches!(result, Ok(Err(Error::Invalid(_)))),
                    "{size:?} from {length} pixels"
                );
                assert!(!atlas.contains(&[key]));
            }
        }
    }

    #[test]
    fn a_full_atlas_preserves_frame_references_through_spill_and_eviction() {
        let mut device = match Wgpu::new() {
            Ok(device) => device,
            Err(Error::NoAdapter(e)) => {
                eprintln!("no GPU here: {e}");
                return;
            }
            Err(e) => panic!("ink device: {e}"),
        };
        let mut atlas = Atlas::paths();
        let target = device.create_target(18, 1).unwrap();
        for frame in 0..3 {
            atlas.begin(&mut device).unwrap();
            assert_eq!(atlas.stats().overflow_bytes, 0);
            assert_eq!(atlas.stats().overflow_textures, 0);
            let mut encoder = Encoder::new(18, 1);
            for n in 0..18 {
                assert!(atlas.get(&[frame, n]).is_none());
                let alpha = (n * 11 + frame) as u8;
                let entry = atlas
                    .insert(
                        &mut device,
                        vec![frame, n],
                        [510, 510],
                        &vec![alpha; 510 * 510],
                    )
                    .unwrap();
                let mut instance =
                    Instance::new(Kind::Coverage, Brush::Solid, [n as f32, 0., 1., 1.]);
                instance.uv = entry.uv;
                encoder
                    .push(
                        instance,
                        Bindings {
                            path: entry.texture,
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            device
                .render(&encoder.finish(), target, Some([0.; 4]))
                .unwrap();
            let pixels = device.readback(target).unwrap();
            for (n, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                assert_eq!(pixel, &[(n * 11 + frame as usize) as u8; 4]);
            }
            let stats = atlas.stats();
            assert_eq!(stats.entries, 18);
            assert_eq!(stats.bytes, 4 << 20);
            assert_eq!(stats.misses, 18);
            assert_eq!(stats.uploaded_bytes, 18 * 512 * 512);
            assert_eq!(stats.overflow_bytes, 2 * 512 * 512);
            assert_eq!(stats.overflow_textures, 2);
        }
    }
}
