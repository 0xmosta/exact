//! Rotate the completed output, leaving paint geometry in logical coordinates.
use super::*;
use exact_ink::Rotation;

#[derive(Default)]
pub(crate) struct Output {
    pub rotation: Rotation,
    #[cfg(target_os = "linux")]
    scanout: Option<(wgpu::TextureView, Rotation)>,
}

impl Output {
    pub(super) fn finish(
        &mut self,
        backend: &mut dyn Backend,
        target: FrameTarget,
    ) -> Result<Option<Pixmap>, String> {
        #[cfg(target_os = "linux")]
        let target = {
            self.scanout = None;
            if let FrameTarget::Scanout { readback } = target {
                // A mirror reads the physical image. Otherwise the display can turn
                // the logical image in the pass that writes the swapchain.
                let (paint, panel) = if readback {
                    (self.rotation, Rotation::R0)
                } else {
                    (Rotation::R0, self.rotation)
                };
                if let Some(result) = backend.finish_scanout(paint, readback) {
                    let (view, pixels) = result?;
                    self.scanout = Some((view, panel));
                    return Ok(pixels);
                }
                FrameTarget::Pixels
            } else {
                target
            }
        };
        if self.rotation == Rotation::R0 || target == FrameTarget::Geometry {
            return backend.finish_for(target);
        }
        if let Some(pixels) = backend.finish_rotated(self.rotation) {
            return pixels.map(Some);
        }
        let pixels = backend
            .finish_for(target)?
            .ok_or("rotation requires a pixel output")?;
        self.rotate(&pixels).map(Some)
    }

    /// A quarter turn copies whole pixels, so it resamples nothing and opens no GPU device.
    fn rotate(&self, pixels: &Pixmap) -> Result<Pixmap, String> {
        let (w, h) = (pixels.width() as usize, pixels.height() as usize);
        let [width, height] = self.rotation.size([pixels.width(), pixels.height()]);
        let mut output = Pixmap::new(width, height).ok_or("invalid rotated pixels")?;
        let from = pixels.pixels();
        let to = output.pixels_mut();
        match self.rotation {
            Rotation::R0 => to.copy_from_slice(from),
            Rotation::R180 => {
                for (to, from) in to.iter_mut().zip(from.iter().rev()) {
                    *to = *from;
                }
            }
            // A turned row is a logical column: bottom to top at 90; at 270 top to bottom,
            // last column first.
            Rotation::R90 => {
                for (x, row) in to.chunks_exact_mut(h).enumerate() {
                    for (y, to) in row.iter_mut().rev().enumerate() {
                        *to = from[y * w + x];
                    }
                }
            }
            Rotation::R270 => {
                for (x, row) in to.chunks_exact_mut(h).rev().enumerate() {
                    for (y, to) in row.iter_mut().enumerate() {
                        *to = from[y * w + x];
                    }
                }
            }
        }
        Ok(output)
    }
}

impl Painter {
    #[cfg(target_os = "linux")]
    pub(crate) fn take_scanout(&mut self) -> Option<(wgpu::TextureView, Rotation)> {
        self.output.scanout.take()
    }

    pub(crate) fn output_rotation(&self) -> Rotation {
        self.output.rotation
    }
}

impl<D: exact_runner::DataSource> crate::presenter::Presenter<D> {
    /// Clockwise output rotation. Captures show the same framebuffer as the panel;
    /// layout, agent targets and hit boxes retain logical coordinates.
    pub(crate) fn set_output_rotation(&mut self, rotation: Rotation) {
        self.brush.output = Output {
            rotation,
            #[cfg(target_os = "linux")]
            scanout: None,
        };
        self.repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presenter::{PainterChoice, Presenter};

    #[test]
    fn cpu_captures_and_submitted_frames_rotate_after_layout() {
        check_rotation(PainterChoice::Cpu);
    }

    #[test]
    fn gpu_captures_and_submitted_frames_rotate_after_layout() {
        check_rotation(PainterChoice::Ink);
        check_rotation(PainterChoice::Gpu);
    }

    fn check_rotation(choice: PainterChoice) {
        let plan = contract::compile(
            r##"component App
  view
    box width="100%" height="100%" background-color="#ff0000"
      box position="absolute" left=3 top=5 width=17 height=9 background-color="#00ff00"
"##,
        )
        .unwrap()
        .encode();
        let path = std::env::temp_dir().join(format!(
            "exact-rotation-{choice:?}-{}.png",
            std::process::id()
        ));
        for scale in [1., 2.] {
            let opened = Presenter::boot_with(&plan, (), (48., 32.), scale, ".".into(), choice);
            let opened = match choice {
                PainterChoice::Cpu => Some(opened.unwrap()),
                _ => crate::test_device(opened),
            };
            let Some((mut p, _)) = opened else {
                return;
            };
            for (w, h) in [(48., 32.), (72., 40.)] {
                assert!(p.resize(w, h).is_none());
                p.set_output_rotation(Rotation::R0);
                let base = p.frame();
                for (rotation, degrees) in [
                    (Rotation::R90, 90),
                    (Rotation::R180, 180),
                    (Rotation::R270, 270),
                    (Rotation::R0, 0),
                ] {
                    p.set_output_rotation(rotation);
                    let rotated = p.frame();
                    let viewport = p.host().runner().viewport();
                    assert_eq!((viewport.width, viewport.height), (w as f64, h as f64));
                    let [rw, rh] = rotation.size([base.width(), base.height()]);
                    assert_eq!((rotated.width(), rotated.height()), (rw, rh));
                    for y in 0..base.height() {
                        for x in 0..base.width() {
                            let (dx, dy) = match rotation {
                                Rotation::R0 => (x, y),
                                Rotation::R90 => (base.height() - 1 - y, x),
                                Rotation::R180 => (base.width() - 1 - x, base.height() - 1 - y),
                                Rotation::R270 => (y, base.width() - 1 - x),
                            };
                            assert_eq!(
                                rotated.pixel(dx, dy),
                                base.pixel(x, y),
                                "{choice:?} {rotation:?} {x},{y}"
                            );
                        }
                    }
                    let submitted = p.display_frame().unwrap();
                    assert_eq!(submitted.pixels.data(), rotated.data());
                    assert!(p.display_complete(&submitted));
                    let reply: serde_json::Value =
                        serde_json::from_str(&p.screenshot(path.to_str().unwrap()).unwrap())
                            .unwrap();
                    let capture = Pixmap::load_png(&path).unwrap();
                    std::fs::remove_file(&path).unwrap();
                    assert_eq!((capture.width(), capture.height()), (rw, rh));
                    assert_eq!(capture.data(), rotated.data());
                    assert_eq!(reply["w"], rw as f32 / scale);
                    assert_eq!(reply["h"], rh as f32 / scale);
                    assert_eq!(reply["rotation"], degrees);
                }
            }
        }
    }
}
