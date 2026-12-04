use super::*;
use objc2_foundation::NSRange;

impl Metal {
    pub(super) fn mip_views(
        texture: &Texture,
    ) -> Result<Vec<Retained<ProtocolObject<dyn MTLTexture>>>> {
        let levels = texture.desc.levels();
        let mut views = Vec::with_capacity(levels as usize);
        for level in 0..levels {
            // SAFETY: each view has one existing mip and slice zero.
            let view = unsafe {
                texture
                    .raw
                    .newTextureViewWithPixelFormat_textureType_levels_slices(
                        MTLPixelFormat::RGBA8Unorm,
                        MTLTextureType::Type2D,
                        NSRange::new(level as usize, 1),
                        NSRange::new(0, 1),
                    )
            }
            .ok_or_else(|| Error::Device("mip view allocation".into()))?;
            views.push(view);
        }
        Ok(views)
    }

    // Metal's mip blit linearly samples odd dimensions (3→1 selects the
    // middle pixel). Use the dedicated `vs_mip`/`fs_mip` area filter, as wgpu does.
    pub(super) fn area_mips(
        &self,
        desc: TextureDesc,
        views: &[Retained<ProtocolObject<dyn MTLTexture>>],
        command: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> Result<()> {
        for level in 1..views.len() {
            let width = (desc.width >> level).max(1);
            let height = (desc.height >> level).max(1);
            let pass = MTLRenderPassDescriptor::new();
            // SAFETY: attachment zero is in range.
            let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
            attachment.setTexture(Some(&views[level]));
            attachment.setLoadAction(MTLLoadAction::DontCare);
            attachment.setStoreAction(MTLStoreAction::Store);
            let encoder = command
                .renderCommandEncoderWithDescriptor(&pass)
                .ok_or_else(|| Error::Device("mip encoder".into()))?;
            encoder.setRenderPipelineState(&self.mip_pipeline);
            encoder.setViewport(MTLViewport {
                originX: 0.,
                originY: 0.,
                width: width as f64,
                height: height as f64,
                znear: 0.,
                zfar: 1.,
            });
            // SAFETY: `fs_mip` reads only `picture` at texture index 4 (binding 5 - 1);
            // `vs_mip` uses no vertex buffers; source and destination are distinct mips.
            unsafe {
                encoder.setFragmentTexture_atIndex(Some(&views[level - 1]), 4);
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                    1,
                    0,
                );
            }
            encoder.endEncoding();
        }
        Ok(())
    }
}
