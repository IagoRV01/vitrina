//! wgpu renderer: one pipeline, a glyph atlas, image textures, one canvas per surface.
//! On Wayland a canvas presents to the layer surface; on Windows it renders off-screen and
//! the frame is read back for UpdateLayeredWindow (per-pixel alpha, click-through).
use crate::draw::{Inst, Painter};
use crate::text::{Upload, ATLAS};
use std::collections::HashMap;

pub struct ImgData {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub gen: u64,
}

struct ImgTex {
    gen: u64,
    _tex: wgpu::Texture,
    bg: wgpu::BindGroup,
}

enum Out {
    #[allow(dead_code)]
    Surface { surface: wgpu::Surface<'static>, config: wgpu::SurfaceConfiguration },
    #[allow(dead_code)]
    Offscreen { tex: wgpu::Texture, buf: wgpu::Buffer, w: u32, h: u32 },
}

pub struct Canvas {
    out: Out,
    /// Physical position of this canvas inside the area the painter draws (a window that only
    /// covers a part of the screen).
    pub origin: (f32, f32),
    uniform: wgpu::Buffer,
    bg0: wgpu::BindGroup,
    inst_buf: wgpu::Buffer,
    inst_cap: u64,
}

pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    bgl0: wgpu::BindGroupLayout,
    bgl1: wgpu::BindGroupLayout,
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    dummy_bg: wgpu::BindGroup,
    pipeline: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    images: HashMap<u64, ImgTex>,
}

impl Gpu {
    pub fn new() -> Gpu {
        #[cfg(windows)]
        let (backends, power) = (if std::env::var_os("VITRINA_VULKAN").is_some() { wgpu::Backends::VULKAN } else { wgpu::Backends::DX12 }, wgpu::PowerPreference::LowPower);
        #[cfg(not(windows))]
        let (backends, power) = (wgpu::Backends::VULKAN | wgpu::Backends::GL, wgpu::PowerPreference::HighPerformance);
        let pick = |b: wgpu::Backends| {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: b, ..Default::default() });
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: power,
                compatible_surface: None,
                force_fallback_adapter: false,
            }))
            .ok()?;
            Some((instance, adapter))
        };
        // DirectX 12 first on Windows (no Vulkan loader to scan); anything else as a fallback
        let (instance, adapter) = pick(backends)
            .or_else(|| pick(wgpu::Backends::all() - backends))
            .expect("no hay GPU compatible (Vulkan/DirectX 12)");
        crate::util::log(&format!("GPU: {} ({:?})", adapter.get_info().name, adapter.get_info().backend));
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("vitrina"),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            // small heaps that grow on demand; the default reserves hundreds of MB up front
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .expect("no se pudo crear el dispositivo GPU");

        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bgl0"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bgl1"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atlas"),
            size: wgpu::Extent3d { width: ATLAS, height: ATLAS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let atlas_view = atlas.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let mut gpu = Gpu {
            dummy_bg: Self::make_img_bg(&device, &queue, &bgl1, 1, 1, &[255, 255, 255, 255], false).1,
            instance,
            adapter,
            device,
            queue,
            bgl0,
            bgl1,
            atlas,
            atlas_view,
            sampler,
            pipeline: None,
            images: HashMap::new(),
        };
        gpu.images.clear();
        gpu
    }

    fn make_img_bg(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bgl1: &wgpu::BindGroupLayout,
        w: u32,
        h: u32,
        rgba: &[u8],
        mips: bool,
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let levels = if mips { 32 - w.max(h).leading_zeros() } else { 1 };
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("img"),
            size,
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            size,
        );
        // each level is the 2x2 average of the previous one
        let (mut pw, mut ph, mut prev) = (w, h, std::borrow::Cow::Borrowed(rgba));
        for level in 1..levels {
            let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
            let mut out = vec![0u8; (nw * nh * 4) as usize];
            for y in 0..nh {
                for x in 0..nw {
                    let (x0, y0) = (x * 2, y * 2);
                    let (x1, y1) = ((x0 + 1).min(pw - 1), (y0 + 1).min(ph - 1));
                    let at = |xx: u32, yy: u32| ((yy * pw + xx) * 4) as usize;
                    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
                    let o = ((y * nw + x) * 4) as usize;
                    for k in 0..4 {
                        out[o + k] = ((prev[a + k] as u32 + prev[b + k] as u32 + prev[c + k] as u32 + prev[d + k] as u32 + 2) / 4) as u8;
                    }
                }
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &out,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * nw), rows_per_image: Some(nh) },
                wgpu::Extent3d { width: nw, height: nh, depth_or_array_layers: 1 },
            );
            (pw, ph, prev) = (nw, nh, std::borrow::Cow::Owned(out));
        }
        let view = tex.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("img_bg"),
            layout: bgl1,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        (tex, bg)
    }

    fn ensure_pipeline(&mut self, format: wgpu::TextureFormat) {
        if matches!(&self.pipeline, Some((f, _)) if *f == format) {
            return;
        }
        let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vitrina.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layout"),
            bind_group_layouts: &[&self.bgl0, &self.bgl1],
            push_constant_ranges: &[],
        });
        let attrs = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4
        ];
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sdf"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Inst>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        self.pipeline = Some((format, pipeline));
    }

    /// Creates a canvas for a Wayland surface.
    ///
    /// # Safety
    /// `display` and `surface` must be live libwayland pointers that outlive the canvas.
    #[cfg(target_os = "linux")]
    pub unsafe fn create_canvas(&mut self, display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void, w: u32, h: u32) -> Option<Canvas> {
        use raw_window_handle::{RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle};
        use std::ptr::NonNull;
        let rd = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(NonNull::new(display)?));
        let rw = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::new(surface)?));
        let surf = match self.instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: rd,
            raw_window_handle: rw,
        }) {
            Ok(s) => s,
            Err(e) => {
                crate::util::log(&format!("create_surface: {e}"));
                return None;
            }
        };
        let caps = surf.get_capabilities(&self.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
            .unwrap_or(caps.formats[0]);
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else {
            crate::util::log(&format!("sin alfa premultiplicado: {:?}", caps.alpha_modes));
            caps.alpha_modes[0]
        };
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: w.max(1),
            height: h.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surf.configure(&self.device, &config);
        self.ensure_pipeline(format);
        Some(self.make_canvas(Out::Surface { surface: surf, config }))
    }

    /// Creates an off-screen canvas whose frames are read back into `Canvas::pixels`.
    #[allow(dead_code)]
    pub fn create_offscreen(&mut self, w: u32, h: u32) -> Canvas {
        let format = wgpu::TextureFormat::Bgra8Unorm;
        self.ensure_pipeline(format);
        let (tex, buf) = self.offscreen_targets(w.max(1), h.max(1));
        self.make_canvas(Out::Offscreen { tex, buf, w: w.max(1), h: h.max(1) })
    }

    fn offscreen_targets(&self, w: u32, h: u32) -> (wgpu::Texture, wgpu::Buffer) {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: padded_row(w) as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        (tex, buf)
    }

    fn make_canvas(&self, out: Out) -> Canvas {
        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg0 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg0"),
            layout: &self.bgl0,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.atlas_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let inst_cap = 4096;
        let inst_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("inst"),
            size: inst_cap * std::mem::size_of::<Inst>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Canvas { out, origin: (0.0, 0.0), uniform, bg0, inst_buf, inst_cap }
    }

    pub fn resize(&self, c: &mut Canvas, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        match &mut c.out {
            Out::Surface { surface, config } => {
                if config.width != w || config.height != h {
                    config.width = w;
                    config.height = h;
                    surface.configure(&self.device, config);
                }
            }
            Out::Offscreen { w: ow, h: oh, .. } => {
                if *ow != w || *oh != h {
                    let (tex, buf) = self.offscreen_targets(w, h);
                    c.out = Out::Offscreen { tex, buf, w, h };
                }
            }
        }
    }

    fn upload_atlas(&self, ups: &[Upload]) {
        for u in ups {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: u.x, y: u.y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &u.data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(u.w), rows_per_image: Some(u.h) },
                wgpu::Extent3d { width: u.w, height: u.h, depth_or_array_layers: 1 },
            );
        }
    }

    /// Uploads new pictures. Their pixels are dropped from RAM afterwards: only the GPU needs them.
    pub fn sync_images(&mut self, store: &mut HashMap<u64, ImgData>) {
        for (id, d) in store.iter_mut() {
            let stale = self.images.get(id).map(|t| t.gen != d.gen).unwrap_or(true);
            if stale && d.w > 0 && d.h > 0 && d.rgba.len() >= (d.w * d.h * 4) as usize {
                let (tex, bg) = Self::make_img_bg(&self.device, &self.queue, &self.bgl1, d.w, d.h, &d.rgba, matches!(*id, crate::data::IMG_WALL | crate::data::IMG_SCREEN));
                self.images.insert(*id, ImgTex { gen: d.gen, _tex: tex, bg });
                d.rgba = Vec::new();
            }
        }
        self.images.retain(|id, _| store.contains_key(id));
    }

    /// Draws a frame. Off-screen canvases hand it over in `dst`: BGRA premultiplied, tightly
    /// packed rows, straight from the GPU buffer without a copy in between.
    pub fn render(&mut self, c: &mut Canvas, p: &mut Painter, dst: Option<&mut [u8]>) {
        let ups = std::mem::take(&mut p.text.uploads);
        self.upload_atlas(&ups);
        let (frame, size) = match &c.out {
            Out::Surface { surface, config } => {
                let f = match surface.get_current_texture() {
                    Ok(f) => f,
                    Err(e) => {
                        crate::util::log(&format!("get_current_texture: {e:?}"));
                        surface.configure(&self.device, config);
                        match surface.get_current_texture() {
                            Ok(f) => f,
                            Err(_) => return,
                        }
                    }
                };
                (Some(f), (config.width, config.height))
            }
            Out::Offscreen { w, h, .. } => (None, (*w, *h)),
        };
        let n = p.insts.len() as u64;
        if n > c.inst_cap {
            c.inst_cap = n.next_power_of_two();
            c.inst_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("inst"),
                size: c.inst_cap * std::mem::size_of::<Inst>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if n > 0 {
            self.queue.write_buffer(&c.inst_buf, 0, bytemuck::cast_slice(&p.insts));
        }
        let g: [f32; 4] = [size.0 as f32, size.1 as f32, c.origin.0, c.origin.1];
        self.queue.write_buffer(&c.uniform, 0, bytemuck::cast_slice(&g));
        let view = match (&frame, &c.out) {
            (Some(f), _) => f.texture.create_view(&Default::default()),
            (None, Out::Offscreen { tex, .. }) => tex.create_view(&Default::default()),
            _ => return,
        };
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            if n > 0 {
                let pipe = &self.pipeline.as_ref().unwrap().1;
                rp.set_pipeline(pipe);
                rp.set_bind_group(0, &c.bg0, &[]);
                rp.set_vertex_buffer(0, c.inst_buf.slice(..));
                for b in &p.batches {
                    let bg = match b.image {
                        None => &self.dummy_bg,
                        Some(id) => match self.images.get(&id) {
                            Some(t) => &t.bg,
                            None => continue,
                        },
                    };
                    rp.set_bind_group(1, bg, &[]);
                    rp.draw(0..6, b.start..b.end);
                }
            }
        }
        if let Out::Offscreen { tex, buf, w, h } = &c.out {
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo {
                    buffer: buf,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded_row(*w)), rows_per_image: Some(*h) },
                },
                wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
            );
        }
        self.queue.submit(Some(enc.finish()));
        match (frame, &c.out) {
            (Some(f), _) => f.present(),
            (None, Out::Offscreen { buf, w, h, .. }) => {
                let slice = buf.slice(..);
                slice.map_async(wgpu::MapMode::Read, |_| {});
                let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
                let (w, h) = (*w as usize, *h as usize);
                let pr = padded_row(w as u32) as usize;
                if let Some(dst) = dst.filter(|d| d.len() >= w * h * 4) {
                    let data = slice.get_mapped_range();
                    for y in 0..h {
                        dst[y * w * 4..(y + 1) * w * 4].copy_from_slice(&data[y * pr..y * pr + w * 4]);
                    }
                }
                buf.unmap();
            }
            _ => {}
        }
    }
}

/// Bytes per row of a read-back buffer (wgpu wants multiples of 256).
fn padded_row(w: u32) -> u32 {
    (w * 4 + 255) / 256 * 256
}
