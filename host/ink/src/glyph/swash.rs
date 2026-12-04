use crate::atlas::{Atlas, Entry, FxMap, Stats};
use crate::device::{Device, Result};
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform, Vector};

pub struct Font<'a> {
    pub id: [u64; 2],
    pub data: &'a [u8],
    pub index: u32,
    pub coords: &'a [i16],
    pub skew: bool,
}

#[derive(Clone, Copy)]
pub struct Glyph {
    pub entry: Entry,
    pub left: i32,
    pub top: i32,
    pub size: [u32; 2],
    pub color: bool,
}

pub struct Glyphs {
    alpha: Atlas,
    color: Atlas,
    scale: ScaleContext,
    /// Inline fixed-size keys for non-variable fonts (no heap allocation on lookup).
    /// `None` caches empty glyphs (spaces, control chars) in the same probe.
    fixed: FxMap<[u32; 8], Option<Glyph>>,
    variable: FxMap<Vec<u32>, Option<Glyph>>,
    empty_count: usize,
    alpha_evictions: u64,
    color_evictions: u64,
    #[cfg(windows)]
    directwrite: Option<crate::device::directwrite::DirectWrite>,
}

impl Default for Glyphs {
    fn default() -> Self {
        Self {
            alpha: Atlas::glyphs(),
            color: Atlas::colors(),
            scale: ScaleContext::new(),
            fixed: FxMap::default(),
            variable: FxMap::default(),
            empty_count: 0,
            alpha_evictions: 0,
            color_evictions: 0,
            #[cfg(windows)]
            directwrite: None,
        }
    }
}

impl Glyphs {
    /// Whether Swash supplies the glyph placements for this frame.
    pub fn swash_placements(&self) -> bool {
        #[cfg(windows)]
        {
            !directwrite_enabled()
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    pub fn pin(&mut self, texture: crate::instance::TextureId) {
        self.alpha.pin(texture);
        self.color.pin(texture);
    }

    pub fn unpin(&mut self, texture: crate::instance::TextureId) {
        self.alpha.unpin(texture);
        self.color.unpin(texture);
    }

    pub fn touch(&mut self, texture: crate::instance::TextureId) {
        self.alpha.touch(texture);
        self.color.touch(texture);
    }

    #[inline]
    fn sync_evictions(&mut self) {
        let a = self.alpha.evictions();
        let c = self.color.evictions();
        if a != self.alpha_evictions || c != self.color_evictions {
            self.prune_evicted(a, c);
        }
    }

    #[cold]
    fn prune_evicted(&mut self, a: u64, c: u64) {
        self.alpha_evictions = a;
        self.color_evictions = c;
        self.fixed.retain(|k, entry| match entry {
            None => true,
            Some(g) => {
                if g.color {
                    self.color.contains(k)
                } else {
                    self.alpha.contains(k)
                }
            }
        });
        self.variable.retain(|k, entry| match entry {
            None => true,
            Some(g) => {
                if g.color {
                    self.color.contains(k)
                } else {
                    self.alpha.contains(k)
                }
            }
        });
    }

    pub fn begin(&mut self, device: &mut impl Device) -> Result<()> {
        self.alpha.begin(device)?;
        self.color.begin(device)?;
        self.sync_evictions();
        if self.empty_count > 4096 {
            self.fixed.retain(|_, v| v.is_some());
            self.variable.retain(|_, v| v.is_some());
            self.empty_count = 0;
        }
        Ok(())
    }

    /// Submit newly cached masks before a pass samples their atlas entries.
    pub fn flush(&mut self, device: &mut impl Device) -> Result<()> {
        Atlas::flush(&mut [&mut self.alpha, &mut self.color], device)
    }

    pub fn stats(&self) -> (Stats, Stats) {
        (self.alpha.stats(), self.color.stats())
    }

    pub fn get(
        &mut self,
        device: &mut impl Device,
        font: &Font<'_>,
        glyph: u16,
        size: f32,
        phase: u8,
        sigma: f32,
    ) -> Result<Option<Glyph>> {
        // Animated blur shares quarter-pixel radii. @ref LLP 1149 D3.1.
        let sigma = if sigma == 0. {
            0.
        } else if sigma.is_finite() {
            (sigma.max(0.) * 4.).round() / 4.
        } else {
            0.
        };
        let fixed_key = [
            font.id[0] as u32,
            (font.id[0] >> 32) as u32,
            font.index,
            u32::from(glyph),
            size.to_bits(),
            u32::from(phase),
            u32::from(font.skew),
            sigma.to_bits(),
        ];
        self.sync_evictions();
        let var_key = if font.coords.is_empty() {
            if let Some(cached) = self.fixed.get(&fixed_key).copied() {
                if let Some(g) = cached {
                    let atlas = if g.color {
                        &mut self.color
                    } else {
                        &mut self.alpha
                    };
                    atlas.record_hit(g.entry.texture);
                }
                return Ok(cached);
            }
            None
        } else if font.coords.len() <= 8 {
            let mut stack = [0u32; 16];
            stack[..8].copy_from_slice(&fixed_key);
            for (dst, c) in stack[8..8 + font.coords.len()].iter_mut().zip(font.coords) {
                *dst = *c as u16 as u32;
            }
            let slice = &stack[..8 + font.coords.len()];
            if let Some(cached) = self.variable.get(slice).copied() {
                if let Some(g) = cached {
                    let atlas = if g.color {
                        &mut self.color
                    } else {
                        &mut self.alpha
                    };
                    atlas.record_hit(g.entry.texture);
                }
                return Ok(cached);
            }
            Some(slice.to_vec())
        } else {
            let mut key = Vec::with_capacity(8 + font.coords.len());
            key.extend_from_slice(&fixed_key);
            key.extend(font.coords.iter().map(|c| *c as u16 as u32));
            if let Some(cached) = self.variable.get(&key).copied() {
                if let Some(g) = cached {
                    let atlas = if g.color {
                        &mut self.color
                    } else {
                        &mut self.alpha
                    };
                    atlas.record_hit(g.entry.texture);
                }
                return Ok(cached);
            }
            Some(key)
        };
        #[cfg(target_os = "macos")]
        let _trace = crate::device::apple::Trace::new(c"glyph raster");
        let Some(face) = swash::FontRef::from_index(font.data, font.index as usize) else {
            return Ok(None);
        };
        #[cfg(windows)]
        let image =
            if directwrite_enabled() && crate::device::directwrite::DirectWrite::candidate(font) {
                if self.directwrite.is_none() {
                    self.directwrite = Some(
                        crate::device::directwrite::DirectWrite::new()
                            .map_err(|e| crate::device::Error::Device(e.to_string()))?,
                    );
                }
                Some(
                    self.directwrite
                        .as_mut()
                        .unwrap()
                        .raster(font, glyph, size, phase)
                        .map_err(|e| crate::device::Error::Device(e.to_string()))?,
                )
            } else {
                None
            };
        #[cfg(not(windows))]
        let image: Option<swash::scale::image::Image> = None;
        let image = image.or_else(|| {
            #[cfg(target_os = "macos")]
            let _trace = crate::device::apple::Trace::new(c"glyph swash");
            let mut scaler = self
                .scale
                .builder_with_id(face, font.id)
                .size(size)
                .hint(true)
                .normalized_coords(font.coords.iter().copied())
                .build();
            Render::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ])
            .format(Format::Alpha)
            .offset(Vector::new(f32::from(phase) * 0.25, 0.))
            .transform(
                font.skew
                    .then(|| Transform::skew(Angle::from_degrees(14.), Angle::from_degrees(0.))),
            )
            .render(&mut scaler, glyph)
        });
        let Some(image) = image.filter(|i| i.placement.width > 0 && i.placement.height > 0) else {
            if let Some(key) = var_key {
                if self.variable.insert(key, None).is_none() {
                    self.empty_count += 1;
                }
            } else if self.fixed.insert(fixed_key, None).is_none() {
                self.empty_count += 1;
            }
            return Ok(None);
        };
        let color = image.content == Content::Color;
        let channels = if color { 4 } else { 1 };
        let mut pixels = match image.content {
            Content::Mask => image.data,
            Content::SubpixelMask => image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[0].max(p[1]).max(p[2]))
                .collect(),
            Content::Color => image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = u16::from(p[3]);
                    [
                        (u16::from(p[0]) * a / 255) as u8,
                        (u16::from(p[1]) * a / 255) as u8,
                        (u16::from(p[2]) * a / 255) as u8,
                        p[3],
                    ]
                })
                .collect(),
        };
        let mut size = [image.placement.width, image.placement.height];
        let pad = if sigma.is_finite() && sigma > 0. {
            (sigma * 3.).ceil().min(256.) as u32
        } else {
            0
        };
        if pad > 0 {
            let expanded = [size[0] + 2 * pad, size[1] + 2 * pad];
            let mut next = vec![0; expanded[0] as usize * expanded[1] as usize * channels];
            for (y, row) in pixels.chunks_exact(size[0] as usize * channels).enumerate() {
                let at = ((y + pad as usize) * expanded[0] as usize + pad as usize) * channels;
                next[at..at + row.len()].copy_from_slice(row);
            }
            pixels = gaussian(&next, expanded, channels, sigma, pad as i32);
            size = expanded;
        }
        let atlas = if color {
            &mut self.color
        } else {
            &mut self.alpha
        };
        atlas.record_miss();
        let atlas_key = match &var_key {
            Some(key) => key.clone(),
            None => fixed_key.to_vec(),
        };
        let entry = atlas.insert(device, atlas_key, size, &pixels)?;
        let result = Glyph {
            entry,
            left: image.placement.left - pad as i32,
            top: image.placement.top + pad as i32,
            size,
            color,
        };
        if let Some(key) = var_key {
            self.variable.insert(key, Some(result));
        } else {
            self.fixed.insert(fixed_key, Some(result));
        }
        Ok(Some(result))
    }
}

fn gaussian(input: &[u8], size: [u32; 2], channels: usize, sigma: f32, radius: i32) -> Vec<u8> {
    let weights: Vec<f32> = (-radius..=radius)
        .map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp())
        .collect();
    let sum: f32 = weights.iter().sum();
    let (w, h) = (size[0] as usize, size[1] as usize);
    let mut source: Vec<f32> = input.iter().map(|v| f32::from(*v)).collect();
    for vertical in [false, true] {
        let mut dest = vec![0.; source.len()];
        for y in 0..h {
            for x in 0..w {
                for c in 0..channels {
                    let mut value = 0.;
                    for (i, weight) in weights.iter().enumerate() {
                        let delta = i as i32 - radius;
                        let (sx, sy) = if vertical {
                            (x as i32, y as i32 + delta)
                        } else {
                            (x as i32 + delta, y as i32)
                        };
                        if sx >= 0 && sy >= 0 && sx < w as i32 && sy < h as i32 {
                            value +=
                                source[(sy as usize * w + sx as usize) * channels + c] * weight;
                        }
                    }
                    dest[(y * w + x) * channels + c] = value / sum;
                }
            }
        }
        source = dest;
    }
    source
        .into_iter()
        .map(|v| v.round().clamp(0., 255.) as u8)
        .collect()
}

/// The oracle's signed quarter-pixel bins, including the negative half-ties.
pub fn subpixel(pos: f32) -> (i32, u8) {
    let trunc = pos as i32;
    let fract = pos - trunc as f32;
    if pos.is_sign_negative() {
        if fract > -0.125 {
            (trunc, 0)
        } else if fract > -0.375 {
            (trunc - 1, 3)
        } else if fract > -0.625 {
            (trunc - 1, 2)
        } else if fract > -0.875 {
            (trunc - 1, 1)
        } else {
            (trunc - 1, 0)
        }
    } else if fract < 0.125 {
        (trunc, 0)
    } else if fract < 0.375 {
        (trunc, 1)
    } else if fract < 0.625 {
        (trunc, 2)
    } else if fract < 0.875 {
        (trunc, 3)
    } else {
        (trunc + 1, 0)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::instance::Bindings;
    use crate::{Brush, Encoder, Instance, Kind, Wgpu};

    #[test]
    fn phases_skew_and_blur_have_distinct_resident_glyphs() {
        let mut device = match Wgpu::new() {
            Ok(d) => d,
            Err(crate::device::Error::NoAdapter(e)) => {
                eprintln!("no GPU: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let data = include_bytes!("../../../../scripts/fixtures/fonts/assets/DejaVuSans.ttf");
        let face = swash::FontRef::from_index(data, 0).unwrap();
        let id = face.charmap().map('A');
        let mut font = Font {
            id: [1, 0],
            data,
            index: 0,
            coords: &[],
            skew: false,
        };
        let mut glyphs = Glyphs::default();
        let target = device.create_target(160, 48).unwrap();
        let mut previous = Vec::new();
        for frame in 0..2 {
            glyphs.begin(&mut device).unwrap();
            let mut encoder = Encoder::new(160, 48);
            let mut bounds = Vec::new();
            for n in 0..6 {
                font.skew = n == 4;
                let g = glyphs
                    .get(
                        &mut device,
                        &font,
                        id,
                        24.,
                        n.min(3),
                        if n == 5 { 1.5 } else { 0. },
                    )
                    .unwrap()
                    .unwrap();
                bounds.push((g.left, g.top, g.size));
                let mut i = Instance::new(
                    Kind::Glyph,
                    Brush::Solid,
                    [
                        n as f32 * 26. + g.left as f32 + 4.,
                        32. - g.top as f32,
                        g.size[0] as f32,
                        g.size[1] as f32,
                    ],
                );
                i.uv = g.entry.uv;
                encoder
                    .push(
                        i,
                        Bindings {
                            glyph: g.entry.texture,
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            glyphs.flush(&mut device).unwrap();
            device
                .render(&encoder.finish(), target, Some([0.; 4]))
                .unwrap();
            let pixels = device.readback(target).unwrap();
            assert!(pixels.iter().any(|v| *v > 0));
            assert!(bounds[5].2[0] > bounds[3].2[0] && bounds[5].2[1] > bounds[3].2[1]);
            assert_eq!(glyphs.stats().0.entries, 6);
            assert_eq!(glyphs.stats().0.misses, if frame == 0 { 6 } else { 0 });
            if frame == 1 {
                assert_eq!(pixels, previous);
            }
            previous = pixels;
        }
        assert_eq!(subpixel(-0.125), (-1, 3));
        assert_eq!(subpixel(0.875), (1, 0));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn nearby_blur_sigmas_reuse_the_quantized_glyph() {
    let mut device = crate::Wgpu::new().unwrap();
    let data = include_bytes!("../../../../scripts/fixtures/fonts/assets/DejaVuSans.ttf");
    let font = Font {
        id: [1, 0],
        data,
        index: 0,
        coords: &[],
        skew: false,
    };
    let id = swash::FontRef::from_index(data, 0)
        .unwrap()
        .charmap()
        .map('8');
    let mut glyphs = Glyphs::default();
    glyphs.begin(&mut device).unwrap();
    let a = glyphs
        .get(&mut device, &font, id, 24., 0, 1.501)
        .unwrap()
        .unwrap();
    let b = glyphs
        .get(&mut device, &font, id, 24., 0, 1.51)
        .unwrap()
        .unwrap();
    assert_eq!((a.entry.texture, a.entry.uv), (b.entry.texture, b.entry.uv));
    assert_eq!(glyphs.stats().0.misses, 1);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn glyph_cache_tracks_empty_variable_coords_and_hits() {
    let mut device = crate::Wgpu::new().unwrap();
    let data = include_bytes!("../../../../scripts/fixtures/fonts/assets/DejaVuSans.ttf");
    let face = swash::FontRef::from_index(data, 0).unwrap();
    let g_a = face.charmap().map('A');
    let g_space = face.charmap().map(' ');
    let fixed_font = Font {
        id: [2, 0],
        data,
        index: 0,
        coords: &[],
        skew: false,
    };
    let var_font = Font {
        coords: &[4096],
        ..fixed_font
    };
    let mut glyphs = Glyphs::default();
    glyphs.begin(&mut device).unwrap();
    assert!(glyphs
        .get(&mut device, &fixed_font, g_space, 24., 0, 0.)
        .unwrap()
        .is_none());
    assert!(glyphs
        .get(&mut device, &fixed_font, g_space, 24., 0, 0.)
        .unwrap()
        .is_none());
    assert_eq!(glyphs.stats().0.misses, 0);

    let first = glyphs
        .get(&mut device, &fixed_font, g_a, 24., 0, 0.)
        .unwrap()
        .unwrap();
    let second = glyphs
        .get(&mut device, &fixed_font, g_a, 24., 0, 0.)
        .unwrap()
        .unwrap();
    assert_eq!(
        (first.entry.texture, first.entry.uv),
        (second.entry.texture, second.entry.uv)
    );
    assert_eq!(glyphs.stats().0.misses, 1);
    assert_eq!(glyphs.stats().0.hits, 1);

    let var1 = glyphs
        .get(&mut device, &var_font, g_a, 24., 0, 0.)
        .unwrap()
        .unwrap();
    let var2 = glyphs
        .get(&mut device, &var_font, g_a, 24., 0, 0.)
        .unwrap()
        .unwrap();
    assert_eq!(
        (var1.entry.texture, var1.entry.uv),
        (var2.entry.texture, var2.entry.uv)
    );
    assert_ne!(first.entry.uv, var1.entry.uv);
    assert_eq!(glyphs.stats().0.misses, 2);
    assert_eq!(glyphs.stats().0.hits, 2);
}

#[cfg(windows)]
fn directwrite_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED
        .get_or_init(|| std::env::var("EXACT_INK_RASTERIZER").as_deref() == Ok("directwrite-audit"))
}
