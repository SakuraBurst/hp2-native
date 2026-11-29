//! The wgpu presenter: one source texture holding the core's raw framebuffer words, one shader,
//! and a draw call used both for the window surface and for the offscreen readback.
//!
//! Formats and conversions:
//!
//! - source texture: `R16Uint`, 512 x 240, filled with the framebuffer's little-endian words
//!   unchanged (`Queue::write_texture`, 1024 bytes per row);
//! - shader: integer `textureLoad` of the texel under the fragment (nearest neighbour, no
//!   filtering), 5-bit to 8-bit expansion `(v << 3) | (v >> 2)`, output `c / 255` with alpha 1;
//! - offscreen readback target: `Rgba8Unorm`, so the shader's `c / 255` is stored as the byte `c`
//!   with no sRGB encoding;
//! - window surface: a non-sRGB 8-bit format when the surface offers one (the values are then
//!   presented as already sRGB-encoded), otherwise an sRGB format rendered through its non-sRGB
//!   view; see [`choose_surface`].

use std::sync::mpsc;

use crate::frame::{Framebuffer, HEIGHT, WIDTH};

/// Format of the texture holding the raw framebuffer words.
pub const SOURCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Uint;

/// Format of the offscreen readback target.
pub const READBACK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const FRAME_WIDTH: u32 = WIDTH as u32;
const FRAME_HEIGHT: u32 = HEIGHT as u32;
const SOURCE_BYTES_PER_ROW: u32 = FRAME_WIDTH * 2;

/// A pixel rectangle of the render target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width, at least 1.
    pub width: u32,
    /// Height, at least 1.
    pub height: u32,
}

/// The largest rectangle with the framebuffer's 512:240 proportions (square pixels) that fits a
/// `target_width` x `target_height` target, centred; the rest is cleared to black. `None` when the
/// target has no pixels.
pub fn letterbox(target_width: u32, target_height: u32) -> Option<Viewport> {
    letterbox_size(target_width, target_height, FRAME_WIDTH, FRAME_HEIGHT)
}
/// Fits the actual source pixel dimensions, including the320x240 movie display.
pub fn letterbox_size(
    target_width: u32,
    target_height: u32,
    width: u32,
    height: u32,
) -> Option<Viewport> {
    if target_width == 0 || target_height == 0 || width == 0 || height == 0 {
        return None;
    }
    let (tw, th) = (u64::from(target_width), u64::from(target_height));
    let (fw, fh) = (u64::from(width), u64::from(height));
    let (width, height) = if tw * fh <= th * fw {
        (tw, (tw * fh / fw).max(1))
    } else {
        ((th * fw / fh).max(1), th)
    };
    let width = u32::try_from(width).ok()?;
    let height = u32::try_from(height).ok()?;
    Some(Viewport {
        x: (target_width - width) / 2,
        y: (target_height - height) / 2,
        width,
        height,
    })
}

/// The surface configuration choice and the reason for it.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceChoice {
    /// The configured surface format.
    pub format: wgpu::TextureFormat,
    /// The format of the views the presenter renders into.
    pub render_format: wgpu::TextureFormat,
    /// Extra view formats in the configuration.
    pub view_formats: Vec<wgpu::TextureFormat>,
    /// The configured color space.
    pub color_space: wgpu::SurfaceColorSpace,
    /// The configured alpha mode.
    pub alpha_mode: wgpu::CompositeAlphaMode,
    /// How shader output becomes surface values.
    pub conversion: &'static str,
}

/// Chooses the surface format: `Bgra8Unorm` or `Rgba8Unorm` when offered (no conversion);
/// otherwise their sRGB variant, rendered through the non-sRGB view so that the written bytes
/// are still the shader's values.
pub fn choose_surface(caps: &wgpu::SurfaceCapabilities) -> Result<SurfaceChoice, String> {
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
    let plain = caps
        .formats
        .iter()
        .copied()
        .find(|format| matches!(format, Bgra8Unorm | Rgba8Unorm));
    let srgb = caps
        .formats
        .iter()
        .copied()
        .find(|format| matches!(format, Bgra8UnormSrgb | Rgba8UnormSrgb));
    let (format, render_format, view_formats, conversion) = match (plain, srgb) {
        (Some(format), _) => (
            format,
            format,
            Vec::new(),
            "none: non-sRGB surface format, the shader's 8-bit values are written unchanged and \
             presented as sRGB-encoded",
        ),
        (None, Some(format)) => (
            format,
            format.remove_srgb_suffix(),
            vec![format.remove_srgb_suffix()],
            "none: sRGB surface format rendered through its non-sRGB view, the shader's 8-bit \
             values are written unchanged",
        ),
        (None, None) => {
            return Err(format!(
                "the surface offers no 8-bit RGBA/BGRA format (formats: {:?})",
                caps.formats
            ));
        }
    };
    let color_space = if caps
        .color_spaces(format)
        .contains(wgpu::SurfaceColorSpaces::SRGB)
    {
        wgpu::SurfaceColorSpace::Srgb
    } else {
        wgpu::SurfaceColorSpace::Auto
    };
    let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        caps.alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    };
    Ok(SurfaceChoice {
        format,
        render_format,
        view_formats,
        color_space,
        alpha_mode,
        conversion,
    })
}

/// The presenter: GPU resources for drawing the framebuffer.
pub struct Presenter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    source: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    rgb24_source: wgpu::Texture,
    rgb24_bind_group: wgpu::BindGroup,
    rgb24: std::cell::Cell<bool>,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipelines: Vec<(wgpu::TextureFormat, bool, wgpu::RenderPipeline)>,
}

impl Presenter {
    /// Creates the source texture, the shader and the bind group.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let source = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hp2-native framebuffer words"),
            size: wgpu::Extent3d {
                width: FRAME_WIDTH,
                height: FRAME_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SOURCE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hp2-native framebuffer layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let source_view = source.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hp2-native framebuffer"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&source_view),
            }],
        });
        let rgb24_source = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hp2-native RGB24 movie"),
            size: wgpu::Extent3d {
                width: 320,
                height: 240,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let rgb24_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hp2-native RGB24 display"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &rgb24_source.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hp2-native pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hp2-native presenter shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        Self {
            device,
            queue,
            source,
            bind_group,
            rgb24_source,
            rgb24_bind_group,
            rgb24: std::cell::Cell::new(false),
            pipeline_layout,
            shader,
            pipelines: Vec::new(),
        }
    }

    /// The device.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The queue.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Copies the framebuffer's raw words into the source texture.
    pub fn upload(&self, framebuffer: &Framebuffer) {
        self.rgb24.set(false);
        self.queue.write_texture(
            self.source.as_image_copy(),
            &framebuffer.rgb5_le_bytes(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SOURCE_BYTES_PER_ROW),
                rows_per_image: Some(FRAME_HEIGHT),
            },
            wgpu::Extent3d {
                width: FRAME_WIDTH,
                height: FRAME_HEIGHT,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Uploads the actual320x240 RGB24 scanout without quantizing its channels.
    pub fn upload_rgb24(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != 320 * 240 * 3 {
            return Err("RGB24 display size".into());
        }
        let rgba = bytes
            .chunks_exact(3)
            .flat_map(|b| [b[0], b[1], b[2], 255])
            .collect::<Vec<_>>();
        self.queue.write_texture(
            self.rgb24_source.as_image_copy(),
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1280),
                rows_per_image: Some(240),
            },
            wgpu::Extent3d {
                width: 320,
                height: 240,
                depth_or_array_layers: 1,
            },
        );
        self.rgb24.set(true);
        Ok(())
    }

    fn pipeline(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some((_, _, pipeline)) = self
            .pipelines
            .iter()
            .find(|(f, rgb24, _)| *f == format && *rgb24 == self.rgb24.get())
        {
            return pipeline.clone();
        }
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("hp2-native presenter pipeline"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some(if self.rgb24.get() {
                        "fs_rgb24"
                    } else {
                        "fs_main"
                    }),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        self.pipelines
            .push((format, self.rgb24.get(), pipeline.clone()));
        pipeline
    }

    /// Clears `view` to black and draws the framebuffer into `viewport`.
    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        viewport: Viewport,
    ) {
        let pipeline = self.pipeline(format);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hp2-native frame"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(
            0,
            if self.rgb24.get() {
                &self.rgb24_bind_group
            } else {
                &self.bind_group
            },
            &[],
        );
        pass.set_viewport(
            viewport.x as f32,
            viewport.y as f32,
            viewport.width as f32,
            viewport.height as f32,
            0.0,
            1.0,
        );
        pass.draw(0..3, 0..1);
    }

    /// Draws the uploaded framebuffer at 1:1 into a new 512 x 240 `Rgba8Unorm` texture with the
    /// same pipeline code as the window, copies it into a buffer and returns its bytes
    /// (row-major RGBA, 2048 bytes per row).
    pub fn read_back(&mut self) -> Result<Vec<u8>, String> {
        let width = if self.rgb24.get() { 320 } else { FRAME_WIDTH };
        let size = wgpu::Extent3d {
            width,
            height: FRAME_HEIGHT,
            depth_or_array_layers: 1,
        };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hp2-native readback target"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: READBACK_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hp2-native readback buffer"),
            size: u64::from(width) * u64::from(FRAME_HEIGHT) * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hp2-native readback"),
            });
        let full = Viewport {
            x: 0,
            y: 0,
            width,
            height: FRAME_HEIGHT,
        };
        self.draw(&mut encoder, &view, READBACK_FORMAT, full);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(FRAME_HEIGHT),
                },
            },
            size,
        );
        self.queue.submit([encoder.finish()]);
        let (sender, receiver) = mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            // The receiver waits below; a failed send only means it is gone.
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("waiting for the readback: {error}"))?;
        receiver
            .recv()
            .map_err(|_| "the readback mapping callback did not run".to_owned())?
            .map_err(|error| format!("mapping the readback buffer: {error}"))?;
        let bytes = buffer
            .get_mapped_range(..)
            .map_err(|error| format!("reading the readback buffer: {error}"))?
            .to_vec();
        buffer.unmap();
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::{Viewport, letterbox};

    #[test]
    fn letterbox_keeps_512_by_240_proportions_centred() {
        let v = |x, y, width, height| {
            Some(Viewport {
                x,
                y,
                width,
                height,
            })
        };
        assert_eq!(letterbox(512, 240), v(0, 0, 512, 240));
        assert_eq!(letterbox(1024, 480), v(0, 0, 1024, 480));
        assert_eq!(letterbox(800, 600), v(0, 112, 800, 375));
        assert_eq!(letterbox(2000, 480), v(488, 0, 1024, 480));
        assert_eq!(letterbox(1, 1000), v(0, 499, 1, 1));
        assert_eq!(letterbox(1000, 1), v(499, 0, 2, 1));
        assert_eq!(letterbox(0, 480), None);
        assert_eq!(letterbox(640, 0), None);
        let big = letterbox(u32::MAX, u32::MAX).unwrap_or(Viewport {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        });
        assert_eq!(big.width, u32::MAX);
        assert!(big.y.checked_add(big.height).is_some());
    }
}
