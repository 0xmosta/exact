//! Direct Metal over the same instances and shader as wgpu. @ref LLP 1149 D5.2.
use super::check_region;
use super::solid;
use super::texture_ids;
use super::{Device, Error, Format, GpuTime, Info, Result, Submission, TextureDesc};
use crate::atlas::FxMap;
use crate::instance::{flags, Bindings, Brush, Frame, Instance, Kind, Scissor, TextureId};
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
};
use objc2_metal::*;
use std::{
    cell::Cell,
    collections::{BTreeMap, VecDeque},
    ptr::NonNull,
    rc::Rc,
    time::Instant,
};

#[cfg(target_os = "macos")]
use super::apple::Trace;

mod atlas;
mod mips;
#[cfg(target_os = "macos")]
mod present;
mod setup;
#[cfg(target_os = "macos")]
pub mod startup;
#[cfg(test)]
mod tests;

struct Texture {
    raw: Retained<ProtocolObject<dyn MTLTexture>>,
    desc: TextureDesc,
    last: Submission,
}

struct Pending {
    command: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    #[cfg(target_os = "macos")]
    receipt: Option<std::sync::mpsc::Receiver<Result<()>>>,
}

/// The spans whose GPU time is wanted (`Device::begin_gpu_span`). A timed
/// command buffer reports its GPU start and end through
/// <https://developer.apple.com/documentation/metal/mtlcommandbuffer/gpustarttime>.
#[derive(Default)]
struct Timing {
    /// The open span's flushed command-buffer submission ids that contain render passes.
    open: Option<Vec<u64>>,
    /// The same of each ended span, oldest first.
    ended: VecDeque<Vec<u64>>,
    /// The GPU start and end of each of their completed command buffers, in milliseconds.
    passes: FxMap<u64, (f64, f64)>,
}

#[derive(Clone)]
pub struct Buffer {
    raw: Retained<ProtocolObject<dyn MTLBuffer>>,
    last: Rc<Cell<Submission>>,
    owner: Rc<()>,
}

#[cfg(target_os = "macos")]
type PreparedPresentation = (
    Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    Rc<crate::present::Thread>,
);

pub struct Metal {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    replace_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    flat_fill_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    rounded_solid_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    glyph_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    mip_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    #[cfg(test)]
    pub(super) general_only: bool,
    sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
    repeat_sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
    buffers: [Buffer; 3],
    next_buffer: usize,
    buffer_used: usize,
    buffer_passes: usize,
    atlas_buffers: [Option<Buffer>; 3],
    next_atlas_buffer: usize,
    white_alpha: Texture,
    white_color: Texture,
    textures: FxMap<TextureId, Texture>,
    next_texture: u64,
    submitted: Submission,
    flushed: Submission,
    has_unflushed: bool,
    open_command: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    open_has_render: bool,
    done: Submission,
    pending: BTreeMap<u64, Pending>,
    retired_textures: Vec<Texture>,
    retired_buffers: Vec<Buffer>,
    owner: Rc<()>,
    error: Option<Error>,
    info: Info,
    timing: Timing,
    #[cfg(target_os = "macos")]
    thread: Option<Rc<crate::present::Thread>>,
    #[cfg(target_os = "macos")]
    window: Option<present::Window>,
    #[cfg(target_os = "macos")]
    prepared_present: Option<PreparedPresentation>,
}

impl Metal {
    pub fn new() -> Result<Self> {
        crate::counters::initialize();
        autoreleasepool(|_| {
            #[cfg(target_os = "macos")]
            let _boot = Trace::new(c"boot Metal constructor");
            let start = Instant::now();
            let device = {
                #[cfg(target_os = "macos")]
                let _trace = Trace::new(c"boot MTLCreateSystemDefaultDevice");
                MTLCreateSystemDefaultDevice()
                    .ok_or_else(|| Error::NoAdapter("MTLCreateSystemDefaultDevice".into()))?
            };
            let queue = {
                #[cfg(target_os = "macos")]
                let _trace = Trace::new(c"boot command queue");
                device
                    .newCommandQueue()
                    .ok_or_else(|| Error::Device("command queue allocation".into()))?
            };
            let adapter = device.name().to_string();
            let device_ms = start.elapsed().as_secs_f64() * 1000.;
            let start = Instant::now();
            let pipelines = setup::pipelines(&device)?;
            let shaders_ms = start.elapsed().as_secs_f64() * 1000.;
            pipelines.save();
            Self::from_parts(
                device,
                queue,
                pipelines,
                Info {
                    adapter,
                    api: "direct Metal".into(),
                    device_ms,
                    shaders_ms,
                    cached: false,
                },
            )
        })
    }

    fn from_parts(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
        pipelines: setup::Pipelines,
        mut info: Info,
    ) -> Result<Self> {
        autoreleasepool(|_| {
            info.cached = pipelines.cached;
            #[cfg(target_os = "macos")]
            let resources = Trace::new(c"boot samplers buffers white textures");
            let sampler = setup::sampler(&device, false)?;
            let repeat_sampler = setup::sampler(&device, true)?;
            let owner = Rc::new(());
            let buffers = [
                buffer(&device, &owner, 192)?,
                buffer(&device, &owner, 192)?,
                buffer(&device, &owner, 192)?,
            ];
            let white_alpha = texture(
                &device,
                TextureDesc {
                    width: 1,
                    height: 1,
                    format: Format::Alpha,
                    mipmapped: false,
                },
            )?;
            let white_color = texture(&device, TextureDesc::rgba(1, 1))?;
            upload(&white_alpha, [0, 0], [1, 1], &[255]);
            upload(&white_color, [0, 0], [1, 1], &[255; 4]);
            #[cfg(target_os = "macos")]
            drop(resources);
            Ok(Self {
                device,
                queue,
                pipeline: pipelines.blend,
                replace_pipeline: pipelines.replace,
                flat_fill_pipeline: pipelines.flat_fill,
                rounded_solid_pipeline: pipelines.rounded_solid,
                glyph_pipeline: pipelines.glyph,
                mip_pipeline: pipelines.mip,
                #[cfg(test)]
                general_only: false,
                sampler,
                repeat_sampler,
                buffers,
                next_buffer: 0,
                buffer_used: 0,
                buffer_passes: 0,
                atlas_buffers: Default::default(),
                next_atlas_buffer: 0,
                white_alpha,
                white_color,
                textures: FxMap::default(),
                next_texture: 1,
                submitted: Submission(0),
                flushed: Submission(0),
                has_unflushed: false,
                open_command: None,
                open_has_render: false,
                done: Submission(0),
                pending: BTreeMap::new(),
                retired_textures: Vec::new(),
                retired_buffers: Vec::new(),
                owner,
                error: None,
                info,
                timing: Timing::default(),
                #[cfg(target_os = "macos")]
                thread: None,
                #[cfg(target_os = "macos")]
                window: None,
                #[cfg(target_os = "macos")]
                prepared_present: None,
            })
        })
    }

    fn texture(&self, id: TextureId) -> Result<&Texture> {
        self.textures
            .get(&id)
            .ok_or_else(|| Error::Invalid(format!("unknown texture {}", id.0)))
    }

    fn slot(&self, id: TextureId, format: Format) -> Result<&ProtocolObject<dyn MTLTexture>> {
        let t = if id.0 == 0 {
            if format == Format::Alpha {
                &self.white_alpha
            } else {
                &self.white_color
            }
        } else {
            self.texture(id)?
        };
        if t.desc.format != format {
            return Err(Error::Invalid("texture slot format".into()));
        }
        Ok(&t.raw)
    }

    fn bindings(&self, b: Bindings) -> Result<[&ProtocolObject<dyn MTLTexture>; 7]> {
        Ok([
            self.slot(b.glyph, Format::Alpha)?,
            self.slot(b.color, Format::Rgba)?,
            self.slot(b.path, Format::Alpha)?,
            self.slot(b.ramp, Format::Rgba)?,
            self.slot(b.image, Format::Rgba)?,
            if b.mask.0 == 0 {
                &*self.white_alpha.raw
            } else {
                &*self.texture(b.mask)?.raw
            },
            self.slot(b.destination, Format::Rgba)?,
        ])
    }

    fn commands(&self) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        self.queue
            .commandBuffer()
            .ok_or_else(|| Error::Device("command buffer allocation".into()))
    }

    fn open_commands(&mut self) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if let Some(command) = &self.open_command {
            return Ok(command.clone());
        }
        let command = self.commands()?;
        self.open_command = Some(command.clone());
        Ok(command)
    }

    fn defer(&mut self) -> Submission {
        self.submitted.0 += 1;
        self.has_unflushed = true;
        self.submitted
    }

    fn flush(&mut self) -> Result<()> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if !self.has_unflushed {
            return Ok(());
        }
        let id = self.submitted;
        self.flushed = id;
        self.has_unflushed = false;
        let command = self.open_command.take();
        let has_render = std::mem::take(&mut self.open_has_render);
        if self.buffer_passes > 0 {
            self.buffers[self.next_buffer].last.set(id);
            self.buffer_passes = 0;
            self.buffer_used = 0;
            self.next_buffer = (self.next_buffer + 1) % self.buffers.len();
        }
        if has_render {
            if let Some(span) = &mut self.timing.open {
                span.push(id.0);
            }
        }
        #[cfg(target_os = "macos")]
        let mut receipt = None;
        if let Some(commands) = &command {
            #[cfg(target_os = "macos")]
            if let Some(thread) = &self.thread {
                let cmd = present::Command(commands.clone());
                match thread.send(move || {
                    cmd.commit();
                    Ok(())
                }) {
                    Ok(sent) => receipt = Some(sent),
                    Err(e) => self.error = Some(e),
                }
            } else {
                commands.commit();
            }
            #[cfg(not(target_os = "macos"))]
            commands.commit();
        }
        self.pending.insert(
            id.0,
            Pending {
                command,
                #[cfg(target_os = "macos")]
                receipt,
            },
        );
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        Ok(())
    }

    fn submit_immediate(
        &mut self,
        commands: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    ) -> Submission {
        #[cfg(target_os = "macos")]
        let mut receipt = None;
        if let Some(commands) = &commands {
            #[cfg(target_os = "macos")]
            if let Some(thread) = &self.thread {
                let command = present::Command(commands.clone());
                match thread.send(move || {
                    command.commit();
                    Ok(())
                }) {
                    Ok(sent) => receipt = Some(sent),
                    Err(e) => self.error = Some(e),
                }
            } else {
                commands.commit();
            }
            #[cfg(not(target_os = "macos"))]
            commands.commit();
        }
        self.submitted.0 += 1;
        self.flushed = self.submitted;
        self.pending.insert(
            self.submitted.0,
            Pending {
                command: commands,
                #[cfg(target_os = "macos")]
                receipt,
            },
        );
        self.submitted
    }

    #[cfg(target_os = "macos")]
    fn committed(&mut self, id: u64, wait: bool) -> Result<bool> {
        use std::sync::mpsc::TryRecvError;
        let pending = self.pending.get_mut(&id).expect("pending submission");
        let Some(receipt) = &pending.receipt else {
            return Ok(true);
        };
        let result = if wait {
            receipt
                .recv()
                .unwrap_or_else(|_| Err(Error::DeviceLost("Metal worker stopped".into())))
        } else {
            match receipt.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => {
                    Err(Error::DeviceLost("Metal worker stopped".into()))
                }
            }
        };
        // Consume the receipt before reporting its error; later polls retain the
        // original failure rather than replacing it with a disconnected channel.
        pending.receipt = None;
        if let Err(error) = result {
            self.error = Some(error.clone());
            return Err(error);
        }
        Ok(true)
    }

    /// CPU access follows GPU completion, including managed-memory synchronization.
    /// https://developer.apple.com/documentation/metal/mtltexture/getbytes(_:bytesperrow:from:mipmaplevel:)
    pub fn readback_level(&mut self, id: TextureId, level: u32) -> Result<Vec<u8>> {
        autoreleasepool(|_| {
            let t = self.texture(id)?;
            if level >= t.desc.levels() {
                return Err(Error::Invalid("mip level".into()));
            }
            #[cfg(target_os = "macos")]
            if t.raw.storageMode() == MTLStorageMode::Managed {
                let raw = t.raw.clone();
                let command = self.open_commands()?;
                let blit = command
                    .blitCommandEncoder()
                    .ok_or_else(|| Error::Device("blit encoder".into()))?;
                // SAFETY: a 2D texture has slice zero; the mip was checked above.
                unsafe {
                    blit.synchronizeTexture_slice_level(&raw, 0, level as usize);
                }
                blit.endEncoding();
                let s = self.defer();
                self.textures.get_mut(&id).unwrap().last = s;
            }
            self.wait(self.last_use(id)?)?;
            let t = self.texture(id)?;
            let width = (t.desc.width >> level).max(1);
            let height = (t.desc.height >> level).max(1);
            let row = width as usize * t.desc.format.channels() as usize;
            let mut pixels = vec![0; row * height as usize];
            // SAFETY: CPU-visible storage, complete GPU writes, a checked mip
            // and a destination large enough for every tightly packed row.
            unsafe {
                t.raw.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                    NonNull::new(pixels.as_mut_ptr()).unwrap().cast(),
                    row,
                    region([0, 0], [width, height]),
                    level as usize,
                );
            }
            Ok(pixels)
        })
    }
}

impl Device for Metal {
    type Buffer = Buffer;
    fn info(&self) -> &Info {
        &self.info
    }
    fn create_buffer(&self, bytes: u64) -> Result<Buffer> {
        let bytes = usize::try_from(bytes).map_err(|_| Error::Invalid("buffer size".into()))?;
        if bytes == 0 || bytes > self.device.maxBufferLength() {
            return Err(Error::Invalid("buffer size".into()));
        }
        buffer(&self.device, &self.owner, bytes)
    }
    fn upload_buffer(&mut self, buffer: &Buffer, offset: u64, data: &[u8]) -> Result<Submission> {
        if !Rc::ptr_eq(&self.owner, &buffer.owner)
            || !offset.is_multiple_of(4)
            || !data.len().is_multiple_of(4)
            || offset
                .checked_add(data.len() as u64)
                .is_none_or(|end| end > buffer.raw.length() as u64)
        {
            return Err(Error::Invalid(
                "instance buffer upload bounds, owner or alignment".into(),
            ));
        }
        self.wait(buffer.last.get())?;
        // SAFETY: the checked range is inside this device's shared buffer; its
        // last GPU read completed, and &mut self serializes writes on this device.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                buffer
                    .raw
                    .contents()
                    .as_ptr()
                    .cast::<u8>()
                    .add(offset as usize),
                data.len(),
            );
        }
        let s = if self.has_unflushed {
            self.defer()
        } else {
            self.submit_immediate(None)
        };
        buffer.last.set(s);
        Ok(s)
    }
    fn create_texture(&mut self, desc: TextureDesc) -> Result<TextureId> {
        #[cfg(target_os = "macos")]
        let _trace = super::apple::Trace::new(c"texture allocate");
        if desc.width == 0 || desc.height == 0 || desc.width > 16384 || desc.height > 16384 {
            return Err(Error::Invalid("texture dimensions".into()));
        }
        if desc.mipmapped && desc.format == Format::Alpha {
            return Err(Error::Unsupported("alpha mip chain"));
        }
        let texture = autoreleasepool(|_| texture(&self.device, desc))?;
        let id = TextureId(self.next_texture);
        self.next_texture += 1;
        #[cfg(target_os = "macos")]
        super::apple::trace_mark(c"texture bytes", || {
            MTLResource::allocatedSize(&*texture.raw) as f64
        });
        self.textures.insert(id, texture);
        Ok(id)
    }
    fn upload_texture(
        &mut self,
        id: TextureId,
        origin: [u32; 2],
        size: [u32; 2],
        data: &[u8],
    ) -> Result<Submission> {
        let desc = self.texture(id)?.desc;
        check_region(desc, origin, size)?;
        if data.len() as u64
            != u64::from(size[0]) * u64::from(size[1]) * u64::from(desc.format.channels())
        {
            return Err(Error::Invalid("texture upload length".into()));
        }
        #[cfg(target_os = "macos")]
        if self.window.is_some() {
            if let Some(error) = &self.error {
                return Err(error.clone());
            }
            // Flush coalesced commands first so queue order on the worker is preserved.
            self.flush()?;
            let command = self
                .queue
                .commandBuffer()
                .ok_or_else(|| Error::Device("upload command buffer allocation".into()))?;
            let texture = self.textures.get(&id).unwrap();
            let window = self.window.as_mut().unwrap();
            let receipt = window.upload(texture, command.clone(), origin, size, data)?;
            self.submitted.0 += 1;
            self.flushed = self.submitted;
            self.pending.insert(
                self.submitted.0,
                Pending {
                    command: Some(command),
                    receipt: Some(receipt),
                },
            );
            self.textures.get_mut(&id).unwrap().last = self.submitted;
            super::apple::trace_mark(c"texture upload submission", || self.submitted.0 as f64);
            return Ok(self.submitted);
        }
        let last = self.last_use(id)?;
        if last > self.flushed {
            // An unflushed pass uses this texture; stage a GPU blit in submission order.
            return self.upload_atlas(&[super::TextureUpload {
                texture: id,
                origin,
                size,
                data: data.to_vec(),
            }]);
        }
        self.wait(last)?;
        upload(self.texture(id)?, origin, size, data);
        let s = if self.has_unflushed {
            self.defer()
        } else {
            self.submit_immediate(None)
        };
        self.textures.get_mut(&id).unwrap().last = s;
        Ok(s)
    }
    fn upload_textures(&mut self, uploads: &[super::TextureUpload]) -> Result<Submission> {
        self.upload_atlas(uploads)
    }
    fn last_use(&self, id: TextureId) -> Result<Submission> {
        Ok(self.texture(id)?.last)
    }
    fn orders_upload(&self, id: TextureId) -> Result<bool> {
        Ok(self.texture(id)?.last > self.flushed)
    }
    fn generate_mips(&mut self, id: TextureId) -> Result<Submission> {
        #[cfg(target_os = "macos")]
        let _trace = super::apple::Trace::new(c"mips encode");
        autoreleasepool(|_| {
            self.completed()?;
            let desc = self.texture(id)?.desc;
            if desc.format != Format::Rgba {
                return Err(Error::Unsupported("alpha mip chain"));
            }
            let pot = desc.width.is_power_of_two() && desc.height.is_power_of_two();
            // Pre-allocate all mip views before touching `open_command` so view
            // allocation failure can never leave partially-encoded mip passes.
            let views = if !pot && desc.levels() > 1 {
                Some(Self::mip_views(self.texture(id)?)?)
            } else {
                None
            };
            let command = self.open_commands()?;
            if pot {
                let t = self.texture(id)?;
                let blit = command
                    .blitCommandEncoder()
                    .ok_or_else(|| Error::Device("blit encoder".into()))?;
                blit.generateMipmapsForTexture(&t.raw);
                blit.endEncoding();
            } else if let Some(views) = &views {
                if let Err(e) = self.area_mips(desc, views, &command) {
                    self.open_command = None;
                    self.error = Some(e.clone());
                    return Err(e);
                }
            }
            let s = self.defer();
            self.textures.get_mut(&id).unwrap().last = s;
            Ok(s)
        })
    }
    fn resize_target(&mut self, id: TextureId, width: u32, height: u32) -> Result<TextureId> {
        let desc = self.texture(id)?.desc;
        if desc.format != Format::Rgba || desc.mipmapped {
            return Err(Error::Invalid("resize requires a target".into()));
        }
        if desc.width == width && desc.height == height {
            return Ok(id);
        }
        let next = self.create_target(width, height)?;
        self.retire_texture(id)?;
        Ok(next)
    }
    fn copy_region(
        &mut self,
        source: TextureId,
        origin: [u32; 2],
        target: TextureId,
        dst: [u32; 2],
        size: [u32; 2],
    ) -> Result<Submission> {
        autoreleasepool(|_| {
            let from = self.texture(source)?;
            let to = self.texture(target)?;
            check_region(from.desc, origin, size)?;
            check_region(to.desc, dst, size)?;
            if source == target || from.desc.format != to.desc.format {
                return Err(Error::Invalid(
                    "copy requires distinct textures of one format".into(),
                ));
            }
            let command = self.open_commands()?;
            let from = self.texture(source)?;
            let to = self.texture(target)?;
            let blit = command
                .blitCommandEncoder()
                .ok_or_else(|| Error::Device("blit encoder".into()))?;
            // SAFETY: checked bounds, distinct textures, same uncompressed format.
            unsafe {
                blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                &from.raw, 0, 0, point(origin), region(origin, size).size, &to.raw, 0, 0, point(dst),
            );
            }
            blit.endEncoding();
            let s = self.defer();
            for id in [source, target] {
                self.textures.get_mut(&id).unwrap().last = s;
            }
            Ok(s)
        })
    }
    fn render(
        &mut self,
        frame: &Frame,
        target: TextureId,
        clear: Option<[f64; 4]>,
    ) -> Result<Submission> {
        autoreleasepool(|_| {
            self.completed()?;
            let desc = self.texture(target)?.desc;
            #[cfg(target_os = "macos")]
            let _trace = super::apple::Trace::new(c"scene encode");
            if desc.format != Format::Rgba || desc.mipmapped {
                return Err(Error::Invalid(
                    "render target must be single-level RGBA".into(),
                ));
            }
            if frame
                .instances
                .iter()
                .any(|i| i.kind_brush & 65535 == Kind::Shadow as u32 && i.flags & flags::CLIP1 == 0)
            {
                return Err(Error::Invalid(
                    "a shadow requires its border box in clip1".into(),
                ));
            }
            let mut prev_validated: Option<Bindings> = None;
            for batch in &frame.batches {
                if batch.instances.start > batch.instances.end
                    || batch.instances.end as usize > frame.instances.len()
                {
                    return Err(Error::Invalid("batch instance range".into()));
                }
                let s = batch.scissor;
                if s.width != 0 && s.height != 0 {
                    check_region(desc, [s.x, s.y], [s.width, s.height])?;
                }
                if prev_validated != Some(batch.bindings) {
                    if texture_ids(batch.bindings).contains(&target) {
                        return Err(Error::Invalid(
                            "a render target cannot sample itself".into(),
                        ));
                    }
                    self.bindings(batch.bindings)?;
                    prev_validated = Some(batch.bindings);
                }
            }
            // Coalesced passes share one instance buffer slot at disjoint offsets.
            let slot = self.next_buffer;
            let bytes: &[u8] = bytemuck::cast_slice(&frame.instances);
            let mut offset = 0usize;
            if !bytes.is_empty() {
                if self.buffer_passes == 0 {
                    self.wait(self.buffers[slot].last.get())?;
                }
                offset = self.buffer_used;
                let needed = offset
                    .checked_add(bytes.len())
                    .ok_or_else(|| Error::Invalid("instance buffer size".into()))?;
                if needed > self.buffers[slot].raw.length() {
                    let capacity = needed.next_power_of_two();
                    let replacement = self.create_buffer(capacity as u64)?;
                    let old = std::mem::replace(&mut self.buffers[slot], replacement);
                    if self.buffer_passes > 0 {
                        self.retired_buffers.push(old);
                    }
                    self.buffer_used = 0;
                    offset = 0;
                }
                // SAFETY: this slot completed (or was freshly allocated) and
                // [offset..offset + bytes.len()] is disjoint from earlier passes in it.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        bytes.as_ptr(),
                        self.buffers[slot]
                            .raw
                            .contents()
                            .as_ptr()
                            .cast::<u8>()
                            .add(offset),
                        bytes.len(),
                    );
                }
            }
            let command = self.open_commands()?;
            let pass = MTLRenderPassDescriptor::new();
            let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
            attachment.setTexture(Some(&self.texture(target)?.raw));
            attachment.setStoreAction(MTLStoreAction::Store);
            attachment.setLoadAction(if clear.is_some() {
                MTLLoadAction::Clear
            } else {
                MTLLoadAction::Load
            });
            if let Some([red, green, blue, alpha]) = clear {
                attachment.setClearColor(MTLClearColor {
                    red,
                    green,
                    blue,
                    alpha,
                });
            }
            let encoder = command
                .renderCommandEncoderWithDescriptor(&pass)
                .ok_or_else(|| Error::Device("render encoder".into()))?;
            let viewport = [desc.width as f32, desc.height as f32, 0., 0.];
            encoder.setViewport(MTLViewport {
                originX: 0.,
                originY: 0.,
                width: desc.width as f64,
                height: desc.height as f64,
                znear: 0.,
                zfar: 1.,
            });
            // SAFETY: Metal copies the 16 viewport bytes; attribute buffer 1
            // holds the checked instance ranges, with a 192-byte descriptor stride.
            unsafe {
                encoder.setVertexBytes_length_atIndex(NonNull::from(&viewport).cast(), 16, 0);
                if !bytes.is_empty() {
                    encoder.setVertexBuffer_offset_atIndex(
                        Some(&self.buffers[slot].raw),
                        offset,
                        1,
                    );
                }
            }

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum ActivePipeline {
                General,
                Replace,
                FlatFill,
                RoundedSolid,
                Glyph,
            }
            #[derive(Clone, Copy, PartialEq, Eq)]
            enum Class {
                RoundedSolid,
                Glyph,
                Shadow,
                General,
            }
            const CLIPS: u32 = flags::CLIP0 | flags::CLIP1 | flags::MASK;
            const RR_SOLID: u32 = Kind::RoundedRect as u32 | ((Brush::Solid as u32) << 16);
            const GLYPH_SOLID: u32 = Kind::Glyph as u32 | ((Brush::Solid as u32) << 16);
            const SHADOW_SOLID: u32 = Kind::Shadow as u32 | ((Brush::Solid as u32) << 16);

            struct MetalSolidPass<'a> {
                encoder: &'a ProtocolObject<dyn MTLRenderCommandEncoder>,
                edge: &'a ProtocolObject<dyn MTLRenderPipelineState>,
                solid: &'a ProtocolObject<dyn MTLRenderPipelineState>,
            }
            impl solid::SolidPass for MetalSolidPass<'_> {
                #[inline]
                fn set_solid(&mut self, solid: bool) {
                    self.encoder
                        .setRenderPipelineState(if solid { self.solid } else { self.edge });
                }
                #[inline]
                fn set_scissor(&mut self, s: Scissor) {
                    self.encoder.setScissorRect(MTLScissorRect {
                        x: s.x as usize,
                        y: s.y as usize,
                        width: s.width as usize,
                        height: s.height as usize,
                    });
                }
                #[inline]
                fn draw(&mut self, start: u32, end: u32) {
                    // SAFETY: start..end is within the validated instance buffer slice.
                    unsafe {
                        self.encoder
                            .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                                MTLPrimitiveType::TriangleStrip,
                                0,
                                4,
                                (end - start) as usize,
                                start as usize,
                            );
                    }
                }
            }

            const TEXTURE_INDICES: [usize; 7] = [0, 1, 2, 3, 4, 6, 7];
            let mut cur_pipeline: Option<ActivePipeline> = None;
            let mut cur_scissor: Option<Scissor> = None;
            let mut cur_textures: [Option<TextureId>; 7] = [None; 7];
            let mut cur_repeat: Option<bool> = None;
            for batch in &frame.batches {
                let s = batch.scissor;
                if s.width == 0 || s.height == 0 || batch.instances.is_empty() {
                    continue;
                }
                if cur_scissor != Some(s) {
                    encoder.setScissorRect(MTLScissorRect {
                        x: s.x as usize,
                        y: s.y as usize,
                        width: s.width as usize,
                        height: s.height as usize,
                    });
                    cur_scissor = Some(s);
                }
                let classify = |i: &Instance| {
                    #[cfg(test)]
                    if self.general_only {
                        return Class::General;
                    }
                    if batch.replace {
                        return Class::General;
                    }
                    match i.kind_brush {
                        RR_SOLID if i.flags == 0 => Class::RoundedSolid,
                        GLYPH_SOLID if i.flags == 0 => Class::Glyph,
                        SHADOW_SOLID if i.flags & !CLIPS == 0 => Class::Shadow,
                        _ => Class::General,
                    }
                };
                let mut pos = batch.instances.start as usize;
                let batch_end = batch.instances.end as usize;
                while pos < batch_end {
                    let selected = classify(&frame.instances[pos]);
                    let mut run_end = pos + 1;
                    while run_end < batch_end && classify(&frame.instances[run_end]) == selected {
                        run_end += 1;
                    }
                    let run = &frame.instances[pos..run_end];
                    let start = pos as u32;
                    let end = run_end as u32;
                    match selected {
                        Class::RoundedSolid => {
                            let active_is_solid = match cur_pipeline {
                                Some(ActivePipeline::FlatFill) => Some(true),
                                Some(ActivePipeline::RoundedSolid) => Some(false),
                                _ => None,
                            };
                            let mut solid_pass = MetalSolidPass {
                                encoder: &encoder,
                                edge: &self.rounded_solid_pipeline,
                                solid: &self.flat_fill_pipeline,
                            };
                            let after =
                                solid::draw(&mut solid_pass, active_is_solid, s, start, run);
                            cur_pipeline = match after {
                                Some(true) => Some(ActivePipeline::FlatFill),
                                Some(false) => Some(ActivePipeline::RoundedSolid),
                                None => cur_pipeline,
                            };
                        }
                        Class::Glyph => {
                            if cur_pipeline != Some(ActivePipeline::Glyph) {
                                encoder.setRenderPipelineState(&self.glyph_pipeline);
                                cur_pipeline = Some(ActivePipeline::Glyph);
                            }
                            if cur_textures[0] != Some(batch.bindings.glyph) {
                                let tex = self.slot(batch.bindings.glyph, Format::Alpha)?;
                                // SAFETY: slot 0 is `glyph_atlas` (`@binding(1)` -> index 0).
                                unsafe {
                                    encoder.setFragmentTexture_atIndex(Some(tex), 0);
                                }
                                cur_textures[0] = Some(batch.bindings.glyph);
                            }
                            if cur_repeat != Some(batch.bindings.repeat) {
                                // SAFETY: sampler 0 is `filtering` (`@binding(6)`).
                                unsafe {
                                    encoder.setFragmentSamplerState_atIndex(
                                        Some(if batch.bindings.repeat {
                                            &self.repeat_sampler
                                        } else {
                                            &self.sampler
                                        }),
                                        0,
                                    );
                                }
                                cur_repeat = Some(batch.bindings.repeat);
                            }
                            // SAFETY: validated instance range and glyph texture/sampler bound.
                            unsafe {
                                encoder
                                    .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                                        MTLPrimitiveType::TriangleStrip,
                                        0,
                                        4,
                                        run.len(),
                                        start as usize,
                                    );
                            }
                        }
                        Class::Shadow | Class::General => {
                            let want = if batch.replace {
                                ActivePipeline::Replace
                            } else {
                                ActivePipeline::General
                            };
                            if cur_pipeline != Some(want) {
                                encoder.setRenderPipelineState(if batch.replace {
                                    &self.replace_pipeline
                                } else {
                                    &self.pipeline
                                });
                                cur_pipeline = Some(want);
                            }
                            let ids = texture_ids(batch.bindings);
                            for i in 0..7 {
                                if cur_textures[i] != Some(ids[i]) {
                                    let tex = match i {
                                        0 | 2 => self.slot(ids[i], Format::Alpha)?,
                                        5 => {
                                            if ids[i].0 == 0 {
                                                &*self.white_alpha.raw
                                            } else {
                                                &*self.texture(ids[i])?.raw
                                            }
                                        }
                                        _ => self.slot(ids[i], Format::Rgba)?,
                                    };
                                    // SAFETY: slots match naga's build.rs bindings; textures are
                                    // live, format-checked and separate from the target.
                                    unsafe {
                                        encoder.setFragmentTexture_atIndex(
                                            Some(tex),
                                            TEXTURE_INDICES[i],
                                        );
                                    }
                                    cur_textures[i] = Some(ids[i]);
                                }
                            }
                            if cur_repeat != Some(batch.bindings.repeat) {
                                // SAFETY: sampler 0 is `filtering`.
                                unsafe {
                                    encoder.setFragmentSamplerState_atIndex(
                                        Some(if batch.bindings.repeat {
                                            &self.repeat_sampler
                                        } else {
                                            &self.sampler
                                        }),
                                        0,
                                    );
                                }
                                cur_repeat = Some(batch.bindings.repeat);
                            }
                            if selected == Class::Shadow {
                                let mut solid_pass = MetalSolidPass {
                                    encoder: &encoder,
                                    edge: &self.rounded_solid_pipeline,
                                    solid: &self.flat_fill_pipeline,
                                };
                                solid::draw_shadow(&mut solid_pass, s, start, run);
                            } else {
                                // SAFETY: validated instance range and all bindings current.
                                unsafe {
                                    encoder
                                        .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                                            MTLPrimitiveType::TriangleStrip,
                                            0,
                                            4,
                                            (end - start) as usize,
                                            start as usize,
                                        );
                                }
                            }
                        }
                    }
                    pos = run_end;
                }
            }
            encoder.endEncoding();
            let s = self.defer();
            self.open_has_render = true;
            if !bytes.is_empty() {
                self.buffer_used = offset + bytes.len();
                self.buffer_passes += 1;
                self.buffers[slot].last.set(s);
            }
            self.textures.get_mut(&target).unwrap().last = s;
            let mut prev_marked: Option<Bindings> = None;
            for batch in &frame.batches {
                if prev_marked != Some(batch.bindings) {
                    for id in texture_ids(batch.bindings) {
                        if id.0 != 0 {
                            self.textures.get_mut(&id).unwrap().last = s;
                        }
                    }
                    prev_marked = Some(batch.bindings);
                }
            }
            Ok(s)
        })
    }
    fn readback(&mut self, id: TextureId) -> Result<Vec<u8>> {
        self.readback_level(id, 0)
    }
    fn wait(&mut self, s: Submission) -> Result<()> {
        #[cfg(target_os = "macos")]
        let _trace = super::apple::Trace::new(c"main resource wait");
        if s > self.submitted {
            return Err(Error::Invalid("unknown submission".into()));
        }
        if s > self.flushed && self.has_unflushed {
            self.flush()?;
        }
        if s <= self.completed()? {
            return Ok(());
        }
        while s > self.done {
            // A coalesced flush records all of its calls under the last call's id.
            let target = self
                .pending
                .range(s.0..)
                .next()
                .map(|(&id, _)| id)
                .unwrap_or(s.0);
            #[cfg(target_os = "macos")]
            for id in self
                .pending
                .range(..=target)
                .map(|(&id, _)| id)
                .collect::<Vec<_>>()
            {
                self.committed(id, true)?;
            }
            // A CPU upload has no command buffer. Waiting on the latest earlier
            // command still covers it because uploads waited on their resource.
            if let Some(command) = self
                .pending
                .range(..=target)
                .rev()
                .find_map(|(_, pending)| pending.command.as_ref())
            {
                command.waitUntilCompleted();
            }
            self.completed()?;
        }
        Ok(())
    }
    fn completed(&mut self) -> Result<Submission> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        while let Some((&id, _)) = self.pending.first_key_value() {
            #[cfg(target_os = "macos")]
            if !self.committed(id, false)? {
                break;
            }
            if let Some(command) = &self.pending[&id].command {
                match command.status() {
                    MTLCommandBufferStatus::Completed => {
                        #[cfg(target_os = "macos")]
                        super::apple::trace_interval(c"gpu command", || {
                            (command.GPUStartTime(), command.GPUEndTime(), id as f64)
                        });
                        let timing = &mut self.timing;
                        if (timing.open.iter().chain(&timing.ended)).any(|s| s.contains(&id)) {
                            let ms = (command.GPUStartTime(), command.GPUEndTime());
                            timing.passes.insert(id, (ms.0 * 1000., ms.1 * 1000.));
                        }
                    }
                    MTLCommandBufferStatus::Error => {
                        let message = command
                            .error()
                            .map(|e| e.to_string())
                            .unwrap_or_else(|| "Metal command failed".into());
                        self.error = Some(Error::Device(message.clone()));
                        return Err(Error::Device(message));
                    }
                    _ => break,
                }
            }
            self.done = Submission(id);
            self.pending.pop_first();
        }
        self.retired_textures.retain(|t| t.last > self.done);
        self.retired_buffers.retain(|b| b.last.get() > self.done);
        Ok(self.done)
    }
    fn retire_texture(&mut self, id: TextureId) -> Result<()> {
        let t = self
            .textures
            .remove(&id)
            .ok_or_else(|| Error::Invalid("retired texture".into()))?;
        #[cfg(target_os = "macos")]
        super::apple::trace_mark(c"texture retired bytes", || {
            MTLResource::allocatedSize(&*t.raw) as f64
        });
        self.retired_textures.push(t);
        self.completed().map(|_| ())
    }
    fn trim(&mut self) -> Result<()> {
        self.wait(self.submitted)?;
        for buffer in &mut self.atlas_buffers {
            if let Some(buffer) = buffer.take() {
                self.retired_buffers.push(buffer);
            }
        }
        for i in 0..3 {
            if self.buffers[i].raw.length() > 192 {
                let new = self.create_buffer(192)?;
                self.retired_buffers
                    .push(std::mem::replace(&mut self.buffers[i], new));
            }
        }
        self.completed()?;
        Ok(())
    }
    fn begin_gpu_span(&mut self) -> Result<()> {
        if self.timing.open.is_some() {
            return Err(Error::Invalid("a GPU span is already open".into()));
        }
        self.flush()?;
        self.timing.open = Some(Vec::new());
        Ok(())
    }
    fn end_gpu_span(&mut self) -> Result<()> {
        if self.timing.open.is_none() {
            return Err(Error::Invalid("no GPU span is open".into()));
        }
        self.flush()?;
        let span = self.timing.open.take().unwrap();
        self.timing.ended.push_back(span);
        Ok(())
    }
    fn gpu_times(&mut self) -> Result<Vec<Option<GpuTime>>> {
        let done = self.completed()?;
        let timing = &mut self.timing;
        let mut times = Vec::new();
        while (timing.ended.front()).is_some_and(|span| span.iter().all(|id| *id <= done.0)) {
            let span = timing.ended.pop_front().unwrap();
            let passes: Vec<_> = (span.iter())
                .filter_map(|id| timing.passes.remove(id))
                .collect();
            times.push(GpuTime::of(&passes));
        }
        Ok(times)
    }
}

fn buffer(device: &ProtocolObject<dyn MTLDevice>, owner: &Rc<()>, bytes: usize) -> Result<Buffer> {
    let raw = device
        .newBufferWithLength_options(bytes, MTLResourceOptions::StorageModeShared)
        .ok_or_else(|| Error::Device("instance buffer allocation".into()))?;
    Ok(Buffer {
        raw,
        last: Rc::new(Cell::new(Submission(0))),
        owner: owner.clone(),
    })
}
fn texture(device: &ProtocolObject<dyn MTLDevice>, desc: TextureDesc) -> Result<Texture> {
    let descriptor = MTLTextureDescriptor::new();
    descriptor.setTextureType(MTLTextureType::Type2D);
    descriptor.setPixelFormat(if desc.format == Format::Alpha {
        MTLPixelFormat::R8Unorm
    } else {
        MTLPixelFormat::RGBA8Unorm
    });
    // SAFETY: the caller checked nonzero dimensions within Metal's limit;
    // levels() gives exactly the mip chain for these dimensions.
    unsafe {
        descriptor.setWidth(desc.width as usize);
        descriptor.setHeight(desc.height as usize);
        descriptor.setMipmapLevelCount(desc.levels() as usize);
    }
    descriptor.setStorageMode(MTLStorageMode::Shared);
    descriptor.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
    let raw = device
        .newTextureWithDescriptor(&descriptor)
        .ok_or_else(|| Error::Device("texture allocation".into()))?;
    Ok(Texture {
        raw,
        desc,
        last: Submission(0),
    })
}
fn upload(texture: &Texture, origin: [u32; 2], size: [u32; 2], data: &[u8]) {
    // SAFETY: callers check the region and byte count, and wait before mutation.
    unsafe {
        texture.raw.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
            region(origin, size),
            0,
            NonNull::new(data.as_ptr().cast_mut()).unwrap().cast(),
            size[0] as usize * texture.desc.format.channels() as usize,
        );
    }
}
fn point([x, y]: [u32; 2]) -> MTLOrigin {
    MTLOrigin {
        x: x as usize,
        y: y as usize,
        z: 0,
    }
}
fn region(origin: [u32; 2], [width, height]: [u32; 2]) -> MTLRegion {
    MTLRegion {
        origin: point(origin),
        size: MTLSize {
            width: width as usize,
            height: height as usize,
            depth: 1,
        },
    }
}
