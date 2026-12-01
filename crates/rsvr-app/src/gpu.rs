//! wgpu on Direct3D 12 (Windows) or Vulkan / OpenGL (Linux): the desktop
//! window's surface, and an offscreen panel for `--screenshot`.

use anyhow::{Context, Result};

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub fn new() -> Result<Gpu> {
        Self::build(None).map(|(g, _)| g)
    }

    /// A device that can draw into `target` (the desktop window), and
    /// that surface.
    pub fn with_surface(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
    ) -> Result<(Gpu, wgpu::Surface<'static>)> {
        let (gpu, surface) = Self::build(Some(target.into()))?;
        Ok((gpu, surface.context("no surface")?))
    }

    fn build(
        target: Option<wgpu::SurfaceTarget<'static>>,
    ) -> Result<(Gpu, Option<wgpu::Surface<'static>>)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: if cfg!(windows) {
                wgpu::Backends::DX12
            } else {
                // Vulkan (the Steam Frame, desktop drivers), OpenGL where
                // there's no Vulkan driver.
                wgpu::Backends::VULKAN | wgpu::Backends::GL
            },
            flags: wgpu::InstanceFlags::empty().with_env(),
            dx12_shader_compiler: wgpu::Dx12Compiler::Fxc,
            gles_minor_version: wgpu::Gles3MinorVersion::Automatic,
        });
        let surface = target
            .map(|t| instance.create_surface(t))
            .transpose()
            .context("creating the window surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface.as_ref(),
        }))
        .context("no suitable GPU adapter")?;
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("rsvr-setup"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .context("requesting a GPU device")?;
        Ok((
            Gpu {
                adapter,
                device,
                queue,
            },
            surface,
        ))
    }
}

/// Draws egui's output into any render target (the dashboard texture, a
/// screenshot, the desktop window).
pub struct Painter {
    renderer: egui_wgpu::Renderer,
}

impl Painter {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Painter {
        Painter {
            renderer: egui_wgpu::Renderer::new(&gpu.device, format, None, 1),
        }
    }

    /// Draw one finished egui frame into `view` (`size` pixels). Returns
    /// how long egui wants until the next repaint (animations), if it does.
    pub fn paint(
        &mut self,
        gpu: &Gpu,
        ctx: &egui::Context,
        out: egui::FullOutput,
        view: &wgpu::TextureView,
        size: [u32; 2],
    ) -> Option<std::time::Duration> {
        let clipped = ctx.tessellate(out.shapes, out.pixels_per_point);
        let desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: out.pixels_per_point,
        };
        for (id, d) in &out.textures_delta.set {
            self.renderer
                .update_texture(&gpu.device, &gpu.queue, *id, d);
        }
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("panel"),
            });
        self.renderer
            .update_buffers(&gpu.device, &gpu.queue, &mut enc, &clipped, &desc);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("panel"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.renderer.render(&mut pass, &clipped, &desc);
        }
        for id in &out.textures_delta.free {
            self.renderer.free_texture(id);
        }
        gpu.queue.submit(Some(enc.finish()));
        out.viewport_output
            .values()
            .next()
            .map(|v| v.repaint_delay)
            .filter(|d| *d < std::time::Duration::from_secs(60))
    }
}

/// An egui page rendered into its own texture (screenshots).
pub struct Panel {
    pub ctx: egui::Context,
    painter: Painter,
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub size: [u32; 2],
    pub ppp: f32,
}

impl Panel {
    pub fn new(gpu: &Gpu, size: [u32; 2], ppp: f32) -> Result<Panel> {
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("panel"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(ppp);
        crate::theme::install_style(&ctx);
        Ok(Panel {
            ctx,
            painter: Painter::new(gpu, format),
            tex,
            view,
            size,
            ppp,
        })
    }

    pub fn points(&self) -> egui::Vec2 {
        egui::vec2(
            self.size[0] as f32 / self.ppp,
            self.size[1] as f32 / self.ppp,
        )
    }

    /// One egui frame, drawn into the texture. Returns how long egui
    /// wants until the next repaint (animations), if it does.
    pub fn render(
        &mut self,
        gpu: &Gpu,
        mut raw: egui::RawInput,
        build: impl FnOnce(&egui::Context),
    ) -> Option<std::time::Duration> {
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.points()));
        let out = self.ctx.run(raw, build);
        self.painter
            .paint(gpu, &self.ctx, out, &self.view, self.size)
    }

    /// Read the texture back as RGBA8 (screenshots).
    pub fn read_rgba(&self, gpu: &Gpu) -> Vec<u8> {
        let [w, h] = self.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.tex.as_image_copy(),
            wgpu::ImageCopyBuffer {
                buffer: &buf,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(enc.finish()));
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.device.poll(wgpu::Maintain::Wait);
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let r = &data[(y * row) as usize..(y * row + w * 4) as usize];
            for px in r.as_chunks::<4>().0 {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]); // BGRA → RGBA
            }
        }
        out
    }
}
