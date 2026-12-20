//! The GPU renderer. The scene is drawn in logical pixels into an offscreen
//! target of any size, then composited onto the output with brightness and
//! transition blending.

use crate::lighting::LightPass;
use crate::scene::{self, Blend, Cmd, Frame, Mix, Quad, Scratch, TexId};
use std::collections::HashMap;

const VERTEX_FLOATS: usize = 34;
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Tex {
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
    w: u32,
    h: u32,
    /// Stored pixels per logical texel.
    scale: u32,
}

struct Batch {
    tex: TexId,
    blend: Blend,
    scissor: [u32; 4],
    first: u32,
    count: u32,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    mix: wgpu::Buffer,
    mix_bind: wgpu::BindGroup,
    shader: wgpu::ShaderModule,
    composite_layout: wgpu::PipelineLayout,
    pipelines: [wgpu::RenderPipeline; 3],
    composites: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    white: Tex,
    textures: HashMap<TexId, Tex>,
    scene: Option<Tex>,
    frozen: Option<Tex>,
    vertices: wgpu::Buffer,
    vertex_capacity: u64,
    scratch: Scratch,
    quads: Vec<Quad>,
    verts: Vec<f32>,
    batches: Vec<Batch>,
    /// Created by the first frame with lighting.
    lighting: Option<LightPass>,
    /// For each texture that could be a tileset sheet: how leafy each of
    /// its 32x32 (logical) cells is, 0..255, and the number of columns.
    leaves: HashMap<TexId, (u32, Vec<u8>)>,
}

/// How leafy each 32x32-logical-texel cell of an RGBA image is, 0..255:
/// mostly green, mostly opaque pictures (bushes, tree crowns, grass tufts,
/// flowers among leaves) score high; trunks, walls, fences and objects low.
/// Only images shaped like tileset sheets are looked at.
fn leafiness(w: u32, h: u32, scale: u32, pixels: &[u8]) -> Option<(u32, Vec<u8>)> {
    let cell = 32 * scale.max(1);
    if w < 8 * cell || w % cell != 0 || h % cell != 0 || h < 8 * cell {
        return None;
    }
    let (cols, rows) = (w / cell, h / cell);
    let mut out = vec![0u8; (cols * rows) as usize];
    for cy in 0..rows {
        for cx in 0..cols {
            let (mut opaque, mut leaf) = (0u32, 0u32);
            for y in (cy * cell..(cy + 1) * cell).step_by(scale as usize) {
                for x in (cx * cell..(cx + 1) * cell).step_by(scale as usize) {
                    let i = ((y * w + x) * 4) as usize;
                    let (r, g, b, a) = (pixels[i] as i32, pixels[i + 1] as i32, pixels[i + 2] as i32, pixels[i + 3]);
                    if a < 128 {
                        continue;
                    }
                    opaque += 1;
                    // Green leaves, and the yellow-green of sunlit ones.
                    if g > b + 12 && g + 6 >= r && g > 40 {
                        leaf += 1;
                    }
                }
            }
            let n = (32 * 32) as f32;
            let cover = opaque as f32 / n;
            let share = if opaque > 0 { leaf as f32 / opaque as f32 } else { 0.0 };
            let smooth = |a: f32, b: f32, x: f32| ((x - a) / (b - a)).clamp(0.0, 1.0);
            let v = smooth(0.3, 0.65, share) * smooth(0.05, 0.2, cover);
            out[(cy * cols + cx) as usize] = (v * 255.0).round() as u8;
        }
    }
    Some((cols, out))
}

/// The graphics instance, on the backends named in `WGPU_BACKEND` (such as
/// `dx12`, `vulkan` or `gl`) when it is set, else on all of them.
pub fn instance() -> wgpu::Instance {
    let backends = wgpu::util::backend_bits_from_env().unwrap_or(wgpu::Backends::all());
    wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..Default::default() })
}

/// A device asking for no more than `adapter` offers. The renderer needs no
/// compute or storage buffers, so it runs on adapters without them (older
/// GPUs and drivers, OpenGL-only ones), where wgpu's default limits would
/// refuse to start.
pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor {
        label: Some("rgx"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        memory_hints: wgpu::MemoryHints::default(),
    }
}

/// Names the adapter for messages: "AMD Radeon ... (Vulkan)".
pub fn adapter_name(adapter: &wgpu::Adapter) -> String {
    let info = adapter.get_info();
    format!("{} ({:?})", info.name, info.backend)
}

/// Opens a GPU device with no window, for tests and screenshots.
pub fn headless_gpu() -> Result<(wgpu::Device, wgpu::Queue), String> {
    let instance = instance();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        .ok_or("no graphics adapter")?;
    pollster::block_on(adapter.request_device(&device_descriptor(&adapter), None))
        .map_err(|e| format!("{}: {e}", adapter_name(&adapter)))
}

fn blend_state(blend: Blend) -> wgpu::BlendState {
    use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as Op};
    let fixed_alpha = BlendComponent { src_factor: F::Zero, dst_factor: F::One, operation: Op::Add };
    match blend {
        Blend::Normal => wgpu::BlendState {
            color: BlendComponent { src_factor: F::SrcAlpha, dst_factor: F::OneMinusSrcAlpha, operation: Op::Add },
            alpha: BlendComponent { src_factor: F::One, dst_factor: F::OneMinusSrcAlpha, operation: Op::Add },
        },
        Blend::Add => wgpu::BlendState {
            color: BlendComponent { src_factor: F::SrcAlpha, dst_factor: F::One, operation: Op::Add },
            alpha: fixed_alpha,
        },
        Blend::Sub => wgpu::BlendState {
            color: BlendComponent { src_factor: F::SrcAlpha, dst_factor: F::One, operation: Op::ReverseSubtract },
            alpha: fixed_alpha,
        },
    }
}

impl Renderer {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Renderer {
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniform = |label| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &uniform_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            });
            (buffer, bind)
        };
        let (globals, globals_bind) = uniform("globals");
        let (mix, mix_bind) = uniform("mix");

        // Nearest sampling keeps pixel art crisp at any scale.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders.wgsl"));
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[&uniform_layout, &tex_layout],
            push_constant_ranges: &[],
        });
        let composite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("composite"),
            bind_group_layouts: &[&uniform_layout, &tex_layout, &tex_layout, &tex_layout],
            push_constant_ranges: &[],
        });

        const ATTRS: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
            0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
            6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x2
        ];
        let pipeline = |blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene"),
                layout: Some(&scene_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: "vs",
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: (VERTEX_FLOATS * 4) as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &ATTRS,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: "fs",
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TARGET_FORMAT,
                        blend: Some(blend_state(blend)),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let pipelines = [pipeline(Blend::Normal), pipeline(Blend::Add), pipeline(Blend::Sub)];

        let vertex_capacity = 1 << 16;
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vertices"),
            size: vertex_capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let r = Renderer {
            white: make_tex(&device, &tex_layout, &sampler, 1, 1),
            device,
            queue,
            tex_layout,
            sampler,
            globals,
            globals_bind,
            mix,
            mix_bind,
            shader,
            composite_layout,
            pipelines,
            composites: HashMap::new(),
            textures: HashMap::new(),
            scene: None,
            frozen: None,
            vertices,
            vertex_capacity,
            scratch: Scratch::default(),
            quads: Vec::new(),
            verts: Vec::new(),
            batches: Vec::new(),
            lighting: None,
            leaves: HashMap::new(),
        };
        r.write_tex(&r.white, &[255, 255, 255, 255]);
        r
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    fn write_tex(&self, tex: &Tex, pixels: &[u8]) {
        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &tex.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(4 * tex.w), rows_per_image: Some(tex.h) },
            wgpu::Extent3d { width: tex.w, height: tex.h, depth_or_array_layers: 1 },
        );
    }

    /// Applies a frame's texture uploads and releases. Call once per frame,
    /// in order, even for frames that are never drawn.
    pub fn apply(&mut self, frame: &Frame) {
        for id in &frame.frees {
            self.textures.remove(id);
            self.leaves.remove(id);
        }
        for up in &frame.uploads {
            if up.width == 0 || up.height == 0 || up.pixels.len() != (up.width * up.height * 4) as usize {
                continue;
            }
            let reuse = self.textures.get(&up.id).is_some_and(|t| t.w == up.width && t.h == up.height);
            if !reuse {
                let tex = make_tex(&self.device, &self.tex_layout, &self.sampler, up.width, up.height);
                self.textures.insert(up.id, tex);
            }
            let tex = self.textures.get_mut(&up.id).unwrap();
            tex.scale = up.scale.max(1);
            self.write_tex(&self.textures[&up.id], &up.pixels);
            match leafiness(up.width, up.height, up.scale.max(1), &up.pixels) {
                Some(l) => {
                    self.leaves.insert(up.id, l);
                }
                None => {
                    self.leaves.remove(&up.id);
                }
            }
        }
    }

    /// `tw`, `th`: the texture's logical size, which `src` is measured in.
    fn push_quad(&mut self, q: &Quad, tw: f32, th: f32) {
        let [w, h] = q.size;
        let (sin, cos) = q.angle.to_radians().sin_cos();
        let bush_start = if q.bush[0] > 0.0 { q.src[3] - q.bush[0] } else { f32::MAX };
        let wrap = match q.wrap {
            Some(_) => [q.src[0] / tw, q.src[1] / th, q.src[2] / tw, q.src[3] / th],
            None => [0.0; 4],
        };
        let corner = |cx: f32, cy: f32| -> [f32; VERTEX_FLOATS] {
            let lx = (cx * w - q.origin[0]) * q.scale[0];
            let ly = (cy * h - q.origin[1]) * q.scale[1];
            // Counter-clockwise on a y-down screen.
            let x = q.pos[0] + lx * cos + ly * sin;
            let y = q.pos[1] - lx * sin + ly * cos;
            let (u, v) = match q.wrap {
                Some(off) => (q.src[0] + off[0] + cx * w, q.src[1] + off[1] + cy * h),
                None => {
                    let fx = if q.mirror { 1.0 - cx } else { cx };
                    (q.src[0] + fx * q.src[2], q.src[1] + cy * q.src[3])
                }
            };
            [
                x, y, u / tw, v / th,
                wrap[0], wrap[1], wrap[2], wrap[3],
                q.color[0], q.color[1], q.color[2], q.color[3],
                q.tone[0], q.tone[1], q.tone[2], q.tone[3],
                q.opacity, cy * q.src[3], bush_start, q.bush[1],
                // Effects: mode, amount, map position of this corner.
                q.fx.mode.code(), q.fx.amount, q.fx.world[0] + cx * w, q.fx.world[1] + cy * h,
                // aux, position inside the cell.
                q.fx.aux[0], q.fx.aux[1], q.fx.local[0] + cx * w, q.fx.local[1] + cy * h,
                // The source rectangle, which effects that move the picture
                // must not sample outside, and the size of a texel.
                q.src[0] / tw, q.src[1] / th, (q.src[0] + q.src[2]) / tw, (q.src[1] + q.src[3]) / th,
                1.0 / tw, 1.0 / th,
            ]
        };
        for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
            self.verts.extend_from_slice(&corner(cx, cy));
        }
    }

    /// Draws `cmds` into the scene target at `size` output pixels.
    pub fn draw(&mut self, frame: &Frame, cmds: &[Cmd], size: (u32, u32)) {
        let (lw, lh) = (frame.width.max(1) as f32, frame.height.max(1) as f32);
        let (pw, ph) = (size.0.clamp(1, 8192), size.1.clamp(1, 8192));
        if !self.scene.as_ref().is_some_and(|t| t.w == pw && t.h == ph) {
            self.scene = Some(make_tex(&self.device, &self.tex_layout, &self.sampler, pw, ph));
        }

        let mut quads = std::mem::take(&mut self.quads);
        let leaves = &self.leaves;
        let leafy = |tex: TexId, src: [f32; 4]| -> f32 {
            let Some((cols, cells)) = leaves.get(&tex) else { return 0.0 };
            let (cx, cy) = ((src[0] / 32.0) as u32, (src[1] / 32.0) as u32);
            cells.get((cy * cols + cx) as usize).map_or(0.0, |&v| v as f32 / 255.0)
        };
        scene::expand_with(cmds, &mut self.scratch, &leafy, &mut quads);
        // Seconds of game time, for things that move on their own.
        let time = self.scratch.lighting.first().map_or(0.0, |(_, l)| (l.time / 60.0) % 3600.0);
        self.verts.clear();
        self.batches.clear();
        let (sx, sy) = (pw as f32 / lw, ph as f32 / lh);
        // The first lighting command splits the batches: those before it
        // are lit. Further lighting commands in the same frame are ignored.
        let light_at = self.scratch.lighting.first().map(|(n, _)| *n);
        let mut light_batch = None;
        for (i, q) in quads.iter().enumerate() {
            if light_at == Some(i) {
                light_batch = Some(self.batches.len());
            }
            if q.opacity <= 0.0 {
                continue;
            }
            let (tw, th) = if q.tex == 0 {
                (1.0, 1.0)
            } else {
                match self.textures.get(&q.tex) {
                    Some(t) => (t.w as f32 / t.scale as f32, t.h as f32 / t.scale as f32),
                    None => continue,
                }
            };
            let x0 = (q.clip[0] * sx).round().clamp(0.0, pw as f32);
            let y0 = (q.clip[1] * sy).round().clamp(0.0, ph as f32);
            let x1 = ((q.clip[0] + q.clip[2]) * sx).round().clamp(0.0, pw as f32);
            let y1 = ((q.clip[1] + q.clip[3]) * sy).round().clamp(0.0, ph as f32);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let scissor = [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32];
            let first = (self.verts.len() / VERTEX_FLOATS) as u32;
            self.push_quad(q, tw, th);
            let fresh = light_batch == Some(self.batches.len());
            match self.batches.last_mut() {
                Some(b) if !fresh && b.tex == q.tex && b.blend == q.blend && b.scissor == scissor => b.count += 6,
                _ => self.batches.push(Batch { tex: q.tex, blend: q.blend, scissor, first, count: 6 }),
            }
        }
        if light_at.is_some() && light_batch.is_none() {
            light_batch = Some(self.batches.len());
        }
        self.quads = quads;

        let bytes: &[u8] = bytemuck::cast_slice(&self.verts);
        if bytes.len() as u64 > self.vertex_capacity {
            self.vertex_capacity = (bytes.len() as u64).next_power_of_two();
            self.vertices = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vertices"),
                size: self.vertex_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue.write_buffer(&self.vertices, 0, bytes);
        self.queue.write_buffer(&self.globals, 0, bytemuck::cast_slice(&[lw, lh, time, 0.0]));

        let mut encoder = self.device.create_command_encoder(&Default::default());
        match light_batch {
            None => self.scene_pass(&mut encoder, 0..self.batches.len(), true),
            Some(split) => {
                self.scene_pass(&mut encoder, 0..split, true);
                let lighting = &self.scratch.lighting[0].1;
                let pass = self.lighting.get_or_insert_with(|| LightPass::new(&self.device, &self.tex_layout));
                let scene = &self.scene.as_ref().unwrap().texture;
                let textures = &self.textures;
                let texture = |id| textures.get(&id).map(|t| (&t.bind, [t.w as f32 / t.scale as f32, t.h as f32 / t.scale as f32]));
                pass.encode(&self.device, &self.queue, &mut encoder, scene, (pw, ph), (lw, lh), lighting, &texture);
                self.scene_pass(&mut encoder, split..self.batches.len(), false);
            }
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Draws `batches[range]` onto the scene target, clearing it first or not.
    fn scene_pass(&self, encoder: &mut wgpu::CommandEncoder, range: std::ops::Range<usize>, clear: bool) {
        let scene = self.scene.as_ref().unwrap();
        let view = scene.texture.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if clear { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.globals_bind, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for b in &self.batches[range] {
            let tex = if b.tex == 0 { &self.white } else { &self.textures[&b.tex] };
            pass.set_pipeline(&self.pipelines[b.blend as usize]);
            pass.set_bind_group(1, &tex.bind, &[]);
            pass.set_scissor_rect(b.scissor[0], b.scissor[1], b.scissor[2], b.scissor[3]);
            pass.draw(b.first..b.first + b.count, 0..1);
        }
    }

    /// Keeps a copy of the current scene image as the frozen image.
    pub fn freeze(&mut self) {
        let Some(scene) = &self.scene else { return };
        let frozen = make_tex(&self.device, &self.tex_layout, &self.sampler, scene.w, scene.h);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(
            scene.texture.as_image_copy(),
            frozen.texture.as_image_copy(),
            wgpu::Extent3d { width: scene.w, height: scene.h, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        self.frozen = Some(frozen);
    }

    /// Draws the scene onto `view` inside `rect` (x, y, w, h in output
    /// pixels), leaving black bars elsewhere.
    pub fn composite(
        &mut self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        rect: [f32; 4],
        mix: Option<Mix>,
        brightness: f32,
    ) {
        let Some(scene) = &self.scene else { return };
        if !self.composites.contains_key(&format) {
            let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("composite"),
                layout: Some(&self.composite_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: "cvs",
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: "cfs",
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            });
            self.composites.insert(format, pipeline);
        }

        // Without a frozen image there is nothing to blend from.
        let mix = mix.filter(|_| self.frozen.is_some());
        let frozen = self.frozen.as_ref().unwrap_or(scene);
        let mask = mix.and_then(|m| self.textures.get(&m.mask));
        let values = match mix {
            Some(m) => [m.t.clamp(0.0, 1.0), brightness, mask.is_some() as u32 as f32, m.vague],
            None => [1.0, brightness, 0.0, 0.0],
        };
        self.queue.write_buffer(&self.mix, 0, bytemuck::cast_slice(&values));

        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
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
            if rect[2] >= 1.0 && rect[3] >= 1.0 {
                pass.set_viewport(rect[0], rect[1], rect[2], rect[3], 0.0, 1.0);
                pass.set_pipeline(&self.composites[&format]);
                pass.set_bind_group(0, &self.mix_bind, &[]);
                pass.set_bind_group(1, &scene.bind, &[]);
                pass.set_bind_group(2, &frozen.bind, &[]);
                pass.set_bind_group(3, &mask.unwrap_or(&self.white).bind, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
    }

    /// The composited image as straight RGBA8 at `width` x `height`.
    pub fn read_composited(&mut self, width: u32, height: u32, mix: Option<Mix>, brightness: f32) -> Vec<u8> {
        let target = make_tex(&self.device, &self.tex_layout, &self.sampler, width, height);
        let view = target.texture.create_view(&Default::default());
        self.composite(&view, TARGET_FORMAT, [0.0, 0.0, width as f32, height as f32], mix, brightness);
        self.read_tex(&target)
    }

    /// Renders `cmds` at the frame's logical size and returns the pixels,
    /// without disturbing the scene on screen.
    pub fn snapshot(&mut self, frame: &Frame, cmds: &[Cmd]) -> Vec<u8> {
        let saved = self.scene.take();
        self.draw(frame, cmds, (frame.width, frame.height));
        let pixels = match &self.scene {
            Some(scene) => self.read_tex(scene),
            None => Vec::new(),
        };
        self.scene = saved;
        pixels
    }

    fn read_tex(&self, tex: &Tex) -> Vec<u8> {
        let row = 4 * tex.w as usize;
        let padded = row.div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * tex.h as usize) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            tex.texture.as_image_copy(),
            wgpu::ImageCopyBuffer {
                buffer: &buffer,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(tex.h),
                },
            },
            wgpu::Extent3d { width: tex.w, height: tex.h, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::Maintain::Wait);
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity(row * tex.h as usize);
        for y in 0..tex.h as usize {
            out.extend_from_slice(&data[y * padded..y * padded + row]);
        }
        out
    }
}

fn make_tex(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    w: u32,
    h: u32,
) -> Tex {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    });
    Tex { texture, bind, w, h, scale: 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Upload;
    use std::sync::Arc;

    const CLIP: [f32; 4] = [0.0, 0.0, 16.0, 16.0];

    trait CloneCmds {
        fn clone_cmds(&self) -> Frame;
    }

    impl CloneCmds for Frame {
        /// A frame drawing the same commands, with no uploads.
        fn clone_cmds(&self) -> Frame {
            Frame { width: self.width, height: self.height, cmds: self.cmds.clone(), brightness: 1.0, ..Default::default() }
        }
    }

    fn frame(cmds: Vec<Cmd>) -> Frame {
        Frame { width: 16, height: 16, cmds, brightness: 1.0, ..Default::default() }
    }

    fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    fn renderer() -> Option<Renderer> {
        // Machines without a GPU skip these tests.
        headless_gpu().ok().map(|(d, q)| Renderer::new(d, q))
    }

    #[test]
    fn solid_quad_blends_clips_and_dims() {
        let Some(mut r) = renderer() else { return };
        let red = Quad::solid([0.0, 0.0, 16.0, 16.0], [1.0, 0.0, 0.0, 1.0], CLIP);
        let half_blue = Quad::solid([0.0, 0.0, 16.0, 16.0], [0.0, 0.0, 1.0, 0.5], [8.0, 0.0, 8.0, 16.0]);
        let f = frame(vec![Cmd::Quad(red), Cmd::Quad(half_blue)]);
        r.apply(&f);
        r.draw(&f, &f.cmds, (16, 16));
        let img = r.read_composited(16, 16, None, 1.0);
        assert_eq!(px(&img, 16, 2, 2), [255, 0, 0, 255]);
        let mixed = px(&img, 16, 12, 2);
        assert!((mixed[0] as i32 - 128).abs() <= 1 && (mixed[2] as i32 - 128).abs() <= 1, "{mixed:?}");
        let dim = r.read_composited(16, 16, None, 0.5);
        assert!((px(&dim, 16, 2, 2)[0] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn textured_quad_samples_its_source_at_double_scale() {
        let Some(mut r) = renderer() else { return };
        // 2x2 texture: red, green / blue, white.
        let pixels = vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let mut f = frame(vec![Cmd::Quad(Quad::image(5, [0.0, 0.0, 2.0, 2.0], [0.0, 0.0, 16.0, 16.0], CLIP))]);
        f.uploads.push(Upload { id: 5, width: 2, height: 2, pixels: Arc::new(pixels), scale: 1 });
        r.apply(&f);
        r.draw(&f, &f.cmds, (32, 32));
        let img = r.read_composited(32, 32, None, 1.0);
        assert_eq!(px(&img, 32, 4, 4), [255, 0, 0, 255]);
        assert_eq!(px(&img, 32, 28, 4), [0, 255, 0, 255]);
        assert_eq!(px(&img, 32, 4, 28), [0, 0, 255, 255]);
        assert_eq!(px(&img, 32, 28, 28), [255, 255, 255, 255]);
    }

    #[test]
    fn scaled_texture_is_addressed_in_logical_texels() {
        let Some(mut r) = renderer() else { return };
        // A 4x4-pixel texture stored at scale 2: logically 2x2, each logical
        // texel a 2x2 block of one colour, with a single odd pixel inside the
        // bottom-right block that only shows when drawn at full detail.
        let colours = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]];
        let mut pixels = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                let c = if (x, y) == (3, 3) { [0, 0, 0, 255] } else { colours[(y / 2) * 2 + x / 2] };
                pixels.extend_from_slice(&c);
            }
        }
        // Logical src rectangles: the right column, and the bottom-right texel.
        let right = Quad::image(7, [1.0, 0.0, 1.0, 2.0], [0.0, 0.0, 8.0, 16.0], CLIP);
        let corner = Quad::image(7, [1.0, 1.0, 1.0, 1.0], [8.0, 0.0, 8.0, 8.0], CLIP);
        let mut f = frame(vec![Cmd::Quad(right), Cmd::Quad(corner)]);
        f.uploads.push(Upload { id: 7, width: 4, height: 4, pixels: Arc::new(pixels), scale: 2 });
        r.apply(&f);
        r.draw(&f, &f.cmds, (32, 32));
        let img = r.read_composited(32, 32, None, 1.0);
        assert_eq!(px(&img, 32, 4, 4), [0, 255, 0, 255]);
        assert_eq!(px(&img, 32, 4, 20), [255, 255, 255, 255]);
        assert_eq!(px(&img, 32, 12, 28), [0, 0, 0, 255], "detail pixel of the bottom-right block");
        // The single logical texel stretched over 16x16 output pixels: its
        // top-left 3/4 is white, the bottom-right quarter the black pixel.
        assert_eq!(px(&img, 32, 18, 2), [255, 255, 255, 255]);
        assert_eq!(px(&img, 32, 28, 12), [0, 0, 0, 255]);
        assert_eq!(px(&img, 32, 28, 2), [255, 255, 255, 255]);
    }

    #[test]
    fn transition_blends_from_the_frozen_image() {
        let Some(mut r) = renderer() else { return };
        let before = frame(vec![Cmd::Quad(Quad::solid([0.0, 0.0, 16.0, 16.0], [1.0, 1.0, 1.0, 1.0], CLIP))]);
        r.draw(&before, &before.cmds, (16, 16));
        r.freeze();
        let after = frame(vec![]);
        r.draw(&after, &after.cmds, (16, 16));
        let mid = r.read_composited(16, 16, Some(Mix { t: 0.25, mask: 0, vague: 0.0 }), 1.0);
        assert!((px(&mid, 16, 8, 8)[0] as i32 - 191).abs() <= 1);
        let done = r.read_composited(16, 16, None, 1.0);
        assert_eq!(px(&done, 16, 8, 8), [0, 0, 0, 255]);
    }

    #[test]
    fn snapshot_leaves_the_scene_alone() {
        let Some(mut r) = renderer() else { return };
        let shown = frame(vec![Cmd::Quad(Quad::solid([0.0, 0.0, 16.0, 16.0], [0.0, 1.0, 0.0, 1.0], CLIP))]);
        r.draw(&shown, &shown.cmds, (16, 16));
        let other = frame(vec![Cmd::Quad(Quad::solid([0.0, 0.0, 16.0, 16.0], [1.0, 0.0, 0.0, 1.0], CLIP))]);
        let snap = r.snapshot(&other, &other.cmds);
        assert_eq!(px(&snap, 16, 8, 8), [255, 0, 0, 255]);
        let img = r.read_composited(16, 16, None, 1.0);
        assert_eq!(px(&img, 16, 8, 8), [0, 255, 0, 255]);
    }

    fn lighting(lights: Vec<crate::scene::Light>, occluders: Vec<[f32; 4]>, size: f32) -> Cmd {
        Cmd::Lighting(crate::scene::Lighting {
            ambient: [0.1, 0.1, 0.1],
            glow: 0.0,
            shadow_length: 1.0,
            clip: [0.0, 0.0, size, size],
            offset: [0.0, 0.0],
            occluders: Arc::new(occluders),
            lights,
            ..Default::default()
        })
    }

    fn point(x: f32, y: f32, radius: f32, shadows: bool) -> crate::scene::Light {
        crate::scene::Light {
            id: 1,
            pos: [x, y],
            radius,
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            falloff: 1.0,
            cone: [0.0; 3],
            shadows,
            size: 1.0,
            ..Default::default()
        }
    }

    fn grey(img: &[u8], w: u32, x: u32, y: u32) -> i32 {
        px(img, w, x, y)[0] as i32
    }

    #[test]
    fn light_brightens_its_centre_and_spares_later_commands() {
        let Some(mut r) = renderer() else { return };
        let full = [0.0, 0.0, 64.0, 64.0];
        let ground = Quad::solid(full, [1.0, 1.0, 1.0, 1.0], full);
        // Drawn after the lighting: a "window" that must stay unlit.
        let ui = Quad::solid([48.0, 0.0, 16.0, 16.0], [0.0, 1.0, 0.0, 1.0], full);
        let cmds = vec![Cmd::Quad(ground), lighting(vec![point(24.0, 40.0, 20.0, false)], vec![], 64.0), Cmd::Quad(ui)];
        let f = Frame { width: 64, height: 64, cmds, brightness: 1.0, ..Default::default() };
        for scale in [1, 3] {
            let n = 64 * scale;
            r.draw(&f, &f.cmds, (n, n));
            let img = r.read_composited(n, n, None, 1.0);
            let centre = grey(&img, n, 24 * scale, 40 * scale);
            let corner = grey(&img, n, 2 * scale, 2 * scale);
            assert!(centre > 200, "centre {centre}");
            assert!((corner - 26).abs() <= 2, "corner shows the ambient level: {corner}");
            assert_eq!(px(&img, n, 56 * scale, 8 * scale), [0, 255, 0, 255], "commands after the lighting are not lit");
            // No hard edge: brightness falls off gradually along a line.
            let line: Vec<i32> = (24..48).map(|x| grey(&img, n, x * scale, 40 * scale)).collect();
            assert!(line.windows(2).all(|w| w[1] <= w[0] + 2), "{line:?}");
            assert!(line.windows(2).all(|w| (w[0] - w[1]).abs() < 40), "{line:?}");
        }
    }

    #[test]
    fn occluder_shades_the_far_side() {
        let Some(mut r) = renderer() else { return };
        let full = [0.0, 0.0, 64.0, 64.0];
        let ground = Quad::solid(full, [1.0, 1.0, 1.0, 1.0], full);
        let wall = vec![[30.0, 20.0, 4.0, 24.0]];
        let open = vec![lighting(vec![point(16.0, 32.0, 40.0, true)], vec![], 64.0)];
        let shut = vec![lighting(vec![point(16.0, 32.0, 40.0, true)], wall, 64.0)];
        let mut shot = |light: Vec<Cmd>| {
            let mut cmds = vec![Cmd::Quad(ground.clone())];
            cmds.extend(light);
            let f = Frame { width: 64, height: 64, cmds, brightness: 1.0, ..Default::default() };
            r.draw(&f, &f.cmds, (64, 64));
            r.read_composited(64, 64, None, 1.0)
        };
        let (a, b) = (shot(open), shot(shut));
        let (lit, shaded) = (grey(&a, 64, 44, 32), grey(&b, 64, 44, 32));
        assert!(shaded + 20 < lit, "behind the wall: {shaded} vs {lit}");
        let (near_a, near_b) = (grey(&a, 64, 20, 32), grey(&b, 64, 20, 32));
        assert!((near_a - near_b).abs() <= 3, "the light's side is unaffected: {near_a} vs {near_b}");
    }

    #[test]
    fn frames_without_lighting_are_unchanged_by_an_earlier_lit_frame() {
        let Some(mut r) = renderer() else { return };
        let full = [0.0, 0.0, 64.0, 64.0];
        let ground = Cmd::Quad(Quad::solid(full, [0.5, 0.25, 1.0, 1.0], full));
        let plain = Frame { width: 64, height: 64, cmds: vec![ground.clone()], brightness: 1.0, ..Default::default() };
        r.draw(&plain, &plain.cmds, (64, 64));
        let before = r.read_composited(64, 64, None, 1.0);
        let lit = Frame {
            cmds: vec![ground, lighting(vec![point(32.0, 32.0, 20.0, false)], vec![], 64.0)],
            ..Frame { width: 64, height: 64, brightness: 1.0, ..Default::default() }
        };
        r.draw(&lit, &lit.cmds, (64, 64));
        assert_ne!(r.read_composited(64, 64, None, 1.0), before);
        r.draw(&plain, &plain.cmds, (64, 64));
        assert_eq!(r.read_composited(64, 64, None, 1.0), before);
        // Snapshots include the lighting.
        let snap = r.snapshot(&lit, &lit.cmds);
        assert!(px(&snap, 64, 2, 2)[0] < 30);
    }

    use crate::scene::{Caster, Light, LightKind, Lighting};

    /// A `size` square of one colour, with `more` drawn on it, lit by `l`
    /// over the whole square (unless `l` has its own clip), at scale 1.
    fn lit_square(r: &mut Renderer, size: u32, ground: [f32; 3], more: &[Quad], mut l: Lighting) -> Vec<u8> {
        let full = [0.0, 0.0, size as f32, size as f32];
        if l.clip == [0.0; 4] {
            l.clip = full;
        }
        let mut cmds = vec![Cmd::Quad(Quad::solid(full, [ground[0], ground[1], ground[2], 1.0], full))];
        cmds.extend(more.iter().cloned().map(Cmd::Quad));
        cmds.push(Cmd::Lighting(l));
        let f = Frame { width: size, height: size, cmds, brightness: 1.0, ..Default::default() };
        r.draw(&f, &f.cmds, (size, size));
        r.read_composited(size, size, None, 1.0)
    }

    fn dim(lights: Vec<Light>, occluders: Vec<[f32; 4]>) -> Lighting {
        Lighting { ambient: [0.1; 3], shadow_length: 1.0, occluders: Arc::new(occluders), lights, ..Default::default() }
    }

    fn shaft(x: f32, y: f32, degrees: f32) -> Light {
        Light {
            id: 7,
            pos: [x, y],
            radius: 96.0,
            cone: [degrees.to_radians(), 0.0, 0.0],
            shadows: true,
            kind: LightKind::Shaft { half_width: 10.0, glass: 8.0, rise: 2.0, spread: 0.05 },
            ..Default::default()
        }
    }

    fn sun(degrees: f32, reach: f32) -> Light {
        Light {
            id: 9,
            radius: reach,
            intensity: 0.5,
            cone: [degrees.to_radians(), 0.0, 0.0],
            shadows: true,
            kind: LightKind::Sun,
            ..Default::default()
        }
    }

    const WHITE: [f32; 3] = [1.0; 3];
    /// White ground in the shade under `sun` and `dim`: ambient plus the
    /// open sky's share of the sunlight.
    const SHADE: i32 = 79;

    #[test]
    fn shaft_lights_its_footprint_and_pane_and_is_shaded() {
        let Some(mut r) = renderer() else { return };
        let open = lit_square(&mut r, 128, WHITE, &[], dim(vec![shaft(64.0, 16.0, 90.0)], vec![]));
        let inside = grey(&open, 128, 64, 50);
        assert!(inside > 180, "floor inside the beam: {inside}");
        // Beside the beam and past its end there is only the diffuse spill.
        let beside = grey(&open, 128, 30, 50);
        assert!(beside > 30 && beside * 2 < inside, "floor beside the beam: {beside}");
        assert!(grey(&open, 128, 64, 122) < 50, "floor past the beam's end: {}", grey(&open, 128, 64, 122));
        assert!(grey(&open, 128, 64, 10) > 230, "the pane glows: {}", grey(&open, 128, 64, 10));
        assert!(grey(&open, 128, 64, 2) < 60, "the wall above the pane only faintly: {}", grey(&open, 128, 64, 2));
        // Fading along its length, soft across its edge.
        let along: Vec<i32> = (20..112).map(|y| grey(&open, 128, 64, y)).collect();
        assert!(along.windows(2).all(|w| w[1] <= w[0] + 1 && w[0] - w[1] < 12), "{along:?}");
        let across: Vec<i32> = (64..100).map(|x| grey(&open, 128, x, 80)).collect();
        assert!(across.windows(2).all(|w| w[1] <= w[0] + 1 && w[0] - w[1] < 60), "{across:?}");
        // Something between the sill and a pixel shades it.
        let far = grey(&open, 128, 64, 90);
        let shut = lit_square(&mut r, 128, WHITE, &[], dim(vec![shaft(64.0, 16.0, 90.0)], vec![[50.0, 60.0, 28.0, 6.0]]));
        assert!(far > 55 && grey(&shut, 128, 64, 90) <= 30, "behind the block: {} vs {far}", grey(&shut, 128, 64, 90));
        assert!((grey(&shut, 128, 64, 50) - inside).abs() <= 3, "before the block");
        // A slanted beam lands to the side.
        let slant = lit_square(&mut r, 128, WHITE, &[], dim(vec![shaft(64.0, 16.0, 60.0)], vec![]));
        assert!(grey(&slant, 128, 84, 50) > 150 && grey(&slant, 128, 50, 50) < 110, "sheared along its direction");
    }

    #[test]
    fn a_high_window_lights_the_floor_further_out_and_not_the_wall_below_it() {
        let Some(mut r) = renderer() else { return };
        // The sill is at y 48; the pane is 16 tall and sits 32 above it.
        let mut high = shaft(64.0, 48.0, 90.0);
        high.kind = LightKind::Shaft { half_width: 10.0, glass: 16.0, rise: 32.0, spread: 0.05 };
        let img = lit_square(&mut r, 128, WHITE, &[], dim(vec![high], vec![]));
        let (pane, below, sill, out) = (grey(&img, 128, 64, 8), grey(&img, 128, 64, 32), grey(&img, 128, 64, 52), grey(&img, 128, 64, 76));
        assert!(pane > 230, "the pane glows: {pane}");
        assert!(below < 70, "the wall between pane and sill: {below}");
        assert!(sill < 130 && out > 180 && out > sill + 60, "the beam lands past the sill: {sill} then {out}");
        // No hard beam shape on the wall: the same just outside the beam's width.
        assert!((below - grey(&img, 128, 78, 32)).abs() < 12, "beside: {}", grey(&img, 128, 78, 32));
    }

    #[test]
    fn a_pane_texture_shapes_the_glow() {
        let Some(mut r) = renderer() else { return };
        // The left half of the pane is glass, the right half is not.
        let pixels = Arc::new(vec![255, 255, 255, 255, 0, 0, 0, 0]);
        r.apply(&Frame { uploads: vec![Upload { id: 9, width: 2, height: 1, pixels, scale: 1 }], ..Default::default() });
        let mut l = shaft(64.0, 48.0, 90.0);
        l.kind = LightKind::Shaft { half_width: 10.0, glass: 16.0, rise: 8.0, spread: 0.05 };
        let plain = lit_square(&mut r, 128, WHITE, &[], dim(vec![l], vec![]));
        assert!(grey(&plain, 128, 58, 32) > 230 && grey(&plain, 128, 70, 32) > 230, "a rectangle without one");
        l.pane = 9;
        l.pane_width = 32.0;
        let masked = lit_square(&mut r, 128, WHITE, &[], dim(vec![l], vec![]));
        assert!(grey(&masked, 128, 54, 32) > 230, "glass: {}", grey(&masked, 128, 54, 32));
        assert!(grey(&masked, 128, 74, 32) < 80, "not glass: {}", grey(&masked, 128, 74, 32));
        // The beam is the same either way.
        assert_eq!(grey(&masked, 128, 64, 80), grey(&plain, 128, 64, 80));
        // A texture that is not there leaves the plain rectangle.
        l.pane = 77;
        assert_eq!(lit_square(&mut r, 128, WHITE, &[], dim(vec![l], vec![])), plain);
    }

    #[test]
    fn window_spills_diffuse_light_in_front_of_its_wall() {
        let Some(mut r) = renderer() else { return };
        // A short beam down the screen from a sill in a wall along the top.
        let mut window = shaft(128.0, 40.0, 90.0);
        window.radius = 60.0;
        let wall = vec![[0.0, 0.0, 256.0, 40.0]];
        let mut l = dim(vec![window], wall.clone());
        l.ambient = [0.0; 3];
        let img = lit_square(&mut r, 256, WHITE, &[], l.clone());
        // Next to the beam at the sill: about a third of the light.
        let near = grey(&img, 256, 150, 46);
        assert!(near > 50 && near < 110, "beside the sill: {near}");
        // Fading smoothly, sideways and ahead, to nothing at 1.8 lengths.
        let side: Vec<i32> = (150..250).map(|x| grey(&img, 256, x, 60)).collect();
        assert!(side.windows(2).all(|w| w[1] <= w[0] + 1 && w[0] - w[1] < 6), "{side:?}");
        let ahead: Vec<i32> = (104..160).map(|y| grey(&img, 256, 128, y)).collect();
        assert!(ahead.windows(2).all(|w| w[1] <= w[0] + 1 && w[0] - w[1] < 6), "{ahead:?}");
        assert!(grey(&img, 256, 128, 106) > 4, "past the beam's end: {}", grey(&img, 256, 128, 106));
        assert_eq!(grey(&img, 256, 128, 152), 0, "beyond 1.8 lengths");
        assert_eq!(grey(&img, 256, 244, 46), 0, "far along the wall");
        // The wall around the window catches a little; far along it, none.
        let face = grey(&img, 256, 150, 30);
        assert!(face > 4 && face < 40, "wall by the window: {face}");
        assert_eq!(grey(&img, 256, 230, 20), 0);
        // What cannot see the sill gets none.
        let mut blocked = wall;
        blocked.push([150.0, 40.0, 8.0, 60.0]);
        l.occluders = Arc::new(blocked);
        let img = lit_square(&mut r, 256, WHITE, &[], l);
        assert!(grey(&img, 256, 170, 60) <= 2, "behind a partition: {}", grey(&img, 256, 170, 60));
        assert!(grey(&img, 256, 100, 60) > 20, "the open side: {}", grey(&img, 256, 100, 60));
    }

    #[test]
    fn sun_lights_evenly_and_shades_the_lee_side() {
        let Some(mut r) = renderer() else { return };
        // Travelling right, past a wall 8 wide.
        let img = lit_square(&mut r, 128, WHITE, &[], dim(vec![sun(0.0, 30.0)], vec![[60.0, 40.0, 8.0, 40.0]]));
        let lit = 153;
        for (x, y) in [(10, 10), (50, 60), (120, 120), (64, 20)] {
            assert!((grey(&img, 128, x, y) - lit).abs() <= 2, "sunlit at {x},{y}: {}", grey(&img, 128, x, y));
        }
        assert!((grey(&img, 128, 74, 60) - SHADE).abs() <= 3, "just behind the wall: {}", grey(&img, 128, 74, 60));
        assert!((grey(&img, 128, 110, 60) - lit).abs() <= 2, "past the shadow's length");
        assert!((grey(&img, 128, 64, 44) - lit).abs() <= 2, "the wall's top is lit");
        // The shadow ends softly.
        let tail: Vec<i32> = (68..110).map(|x| grey(&img, 128, x, 60)).collect();
        assert!(tail.windows(2).all(|w| (w[0] - w[1]).abs() < 25), "{tail:?}");
    }

    #[test]
    fn sun_from_behind_a_wall_leaves_its_face_dark() {
        let Some(mut r) = renderer() else { return };
        let wall = vec![[40.0, 30.0, 80.0, 60.0]];
        // Travelling down the screen: from behind the wall.
        let img = lit_square(&mut r, 160, WHITE, &[], dim(vec![sun(90.0, 24.0)], wall.clone()));
        assert!((grey(&img, 160, 80, 40) - 153).abs() <= 2, "top: {}", grey(&img, 160, 80, 40));
        assert!((grey(&img, 160, 80, 80) - SHADE).abs() <= 3, "face: {}", grey(&img, 160, 80, 80));
        assert!((grey(&img, 160, 80, 98) - SHADE).abs() <= 3, "floor in its shadow: {}", grey(&img, 160, 80, 98));
        assert!((grey(&img, 160, 80, 135) - 153).abs() <= 2, "floor past the shadow");
        // Travelling up the screen: onto the face.
        let img = lit_square(&mut r, 160, WHITE, &[], dim(vec![sun(-90.0, 24.0)], wall));
        assert!((grey(&img, 160, 80, 80) - 153).abs() <= 2, "face: {}", grey(&img, 160, 80, 80));
        assert!((grey(&img, 160, 80, 22) - SHADE).abs() <= 3, "floor behind: {}", grey(&img, 160, 80, 22));
    }

    #[test]
    fn torch_hung_inside_a_thick_wall_lights_the_floor_before_it() {
        let Some(mut r) = renderer() else { return };
        // Rock four tiles deep across the top, as the rows of whole tiles a
        // map gives (abutting, of different widths), with the torch at the
        // centre of a tile in its bottom row; a pillar stands on the floor.
        let rock = vec![
            [0.0, 0.0, 256.0, 64.0],
            [0.0, 64.0, 224.0, 32.0],
            [32.0, 96.0, 224.0, 32.0],
            [150.0, 170.0, 12.0, 30.0],
        ];
        let torch = |shadows| {
            let mut t = point(112.0, 112.0, 120.0, shadows);
            t.size = 6.0;
            t
        };
        for (dx, dy) in [(0.0, 0.0), (0.5, 0.25), (0.25, 0.5)] {
            let shot = |r: &mut Renderer, shadows| {
                let mut l = dim(vec![torch(shadows)], rock.clone());
                l.lights[0].pos = [112.0 + dx, 112.0 + dy];
                l.offset = [dx, dy];
                l.shadow_length = 0.6;
                lit_square(r, 256, WHITE, &[], l)
            };
            let (free, cast) = (shot(&mut r, false), shot(&mut r, true));
            // The floor in front, near and far, straight and to the sides.
            for (x, y) in [(112, 132), (112, 160), (60, 140), (200, 136), (40, 200), (112, 220), (70, 131), (20, 131)] {
                let (a, b) = (grey(&free, 256, x, y), grey(&cast, 256, x, y));
                assert!(b * 10 >= a * 9, "floor at {x},{y} shifted {dx},{dy}: {b} of {a}");
            }
            // The face it hangs on, and the rock above.
            for (x, y) in [(112, 120), (90, 110), (140, 100), (112, 80)] {
                let (a, b) = (grey(&free, 256, x, y), grey(&cast, 256, x, y));
                assert!(b * 10 >= a * 9, "wall at {x},{y}: {b} of {a}");
            }
            // The pillar still throws its shadow.
            assert!(grey(&cast, 256, 158, 204) + 10 < grey(&free, 256, 158, 204), "behind the pillar");
        }
    }

    #[test]
    fn sun_shade_is_soft_and_roofs_stay_evenly_lit() {
        let Some(mut r) = renderer() else { return };
        // A building eight tiles wide and six deep, in rows of tiles, the
        // sun coming from behind it and a little to one side, no ambient.
        let mut walls: Vec<[f32; 4]> = (0..6).map(|i| [64.0, 40.0 + i as f32 * 32.0, 256.0, 32.0]).collect();
        walls[2] = [64.0, 104.0, 258.0, 32.0];
        let mut l = dim(vec![sun(105.0, 48.0)], walls);
        l.ambient = [0.0; 3];
        l.lights[0].intensity = 0.7;
        l.bounce = 0.5;
        l.contact = 0.35;
        let img = lit_square(&mut r, 384, [0.8; 3], &[], l);
        let open = grey(&img, 384, 30, 330);
        assert!(open > 140, "open ground: {open}");
        // The whole roof is as bright as the open ground, with no seams.
        for y in (44..196).step_by(4) {
            for x in (70..316).step_by(6) {
                let v = grey(&img, 384, x, y);
                assert!(v * 10 >= open * 9 && v <= open + 12, "roof at {x},{y}: {v} vs {open}");
            }
        }
        // Its face and the ground behind it are in shade, not in the dark.
        for (x, y) in [(190, 222), (190, 240), (120, 250)] {
            let v = grey(&img, 384, x, y);
            assert!(v * 10 > open * 3 && v * 10 < open * 8, "shade at {x},{y}: {v} vs {open}");
        }
        // The shadow is a band about as long as asked for, ending softly.
        assert!((grey(&img, 384, 190, 300) - open).abs() <= 10, "past the shadow: {}", grey(&img, 384, 190, 300));
        let tail: Vec<i32> = (236..300).map(|y| grey(&img, 384, 190, y)).collect();
        assert!(tail.windows(2).all(|w| (w[0] - w[1]).abs() < 14), "{tail:?}");
    }

    #[test]
    fn black_stays_black_and_the_sun_adds_no_haze() {
        let Some(mut r) = renderer() else { return };
        let black = [0.0; 3];
        // Lit tiles beside an empty, black part of the map.
        let tiles = [Quad::solid([0.0, 0.0, 64.0, 128.0], [0.7, 0.7, 0.7, 1.0], [0.0, 0.0, 128.0, 128.0])];
        let mut warm = sun(150.0, 48.0);
        (warm.color, warm.intensity) = ([1.0, 0.7, 0.44], 0.55);
        let mut l = Lighting {
            ambient: [0.0; 3],
            bounce: 1.0,
            relief: 1.0,
            contact: 1.0,
            exposure: 1.5,
            casters: vec![caster(90.0, 48.0)],
            ..dim(vec![warm, point(100.0, 100.0, 40.0, true), shaft(96.0, 20.0, 90.0)], vec![[70.0, 60.0, 20.0, 20.0]])
        };
        let img = lit_square(&mut r, 128, black, &tiles, l.clone());
        assert!(grey(&img, 128, 30, 30) > 100, "the tiles are lit");
        for y in 0..128 {
            for x in 66..128 {
                assert_eq!(px(&img, 128, x, y), [0, 0, 0, 255], "black at {x},{y} without glow");
            }
        }
        // With glow, lights show in the air over it; the sun does not.
        l.glow = 1.0;
        l.lights.truncate(2);
        let img = lit_square(&mut r, 128, black, &tiles, l.clone());
        assert!(grey(&img, 128, 100, 100) > 20, "haze at the point light: {}", grey(&img, 128, 100, 100));
        assert_eq!(px(&img, 128, 120, 4), [0, 0, 0, 255], "none far from it");
        l.lights.truncate(1);
        let img = lit_square(&mut r, 128, black, &tiles, l.clone());
        for y in (0..128).step_by(3) {
            for x in 66..128 {
                // Tinted bounce at full strength may leave a trace.
                let p = px(&img, 128, x, y);
                assert!(p[0] <= 1 && p[1] <= 1 && p[2] <= 1, "the sun alone, at {x},{y}: {p:?}");
            }
        }
        // Nor does glow fog a sunlit map.
        let hazy = lit_square(&mut r, 128, [0.5, 0.6, 0.4], &tiles, l.clone());
        l.glow = 0.0;
        let clear = lit_square(&mut r, 128, [0.5, 0.6, 0.4], &tiles, l);
        assert!(hazy.iter().zip(&clear).all(|(a, b)| a.abs_diff(*b) <= 1));
    }

    /// A plateau filling the right of a 384 square with a stepped coast,
    /// cut into rectangles two ways: by rows, and by columns.
    fn plateau(by_rows: bool) -> Vec<[f32; 4]> {
        // Left edge of the plateau on each 32-pixel row.
        let coast = [160.0, 160.0, 128.0, 128.0, 96.0, 128.0, 160.0, 160.0, 192.0, 192.0, 160.0, 128.0f32];
        if by_rows {
            return coast.iter().enumerate().map(|(i, x)| [*x, i as f32 * 32.0, 384.0 - x, 32.0]).collect();
        }
        let mut out = Vec::new();
        for col in 3..12 {
            let x = col as f32 * 32.0;
            let mut start = None;
            for row in 0..=12 {
                let solid = row < 12 && coast[row] <= x;
                match (solid, start) {
                    (true, None) => start = Some(row),
                    (false, Some(from)) => {
                        out.push([x, from as f32 * 32.0, 32.0, (row - from) as f32 * 32.0]);
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        out
    }

    #[test]
    fn wall_tops_are_lit_smoothly_however_the_wall_is_cut() {
        let Some(mut r) = renderer() else { return };
        // A fire on the floor before the plateau, with bounce.
        let shot = |r: &mut Renderer, by_rows: bool, lights: Vec<Light>| {
            let mut l = dim(lights, plateau(by_rows));
            l.ambient = [0.0; 3];
            l.bounce = 0.5;
            l.shadow_length = 0.6;
            lit_square(r, 384, [0.7; 3], &[], l)
        };
        let fire = point(60.0, 200.0, 90.0, true);
        let (rows, cols) = (shot(&mut r, true, vec![fire]), shot(&mut r, false, vec![fire]));
        for y in (2..382).step_by(3) {
            for x in (2..382).step_by(3) {
                let (a, b) = (grey(&rows, 384, x, y), grey(&cols, 384, x, y));
                assert!((a - b).abs() <= 2, "cut by rows or by columns, at {x},{y}: {a} vs {b}");
            }
        }
        // Deep in the top there is only indirect light: no steps, no streaks.
        assert!(grey(&rows, 384, 230, 150) > 3, "the top gets some: {}", grey(&rows, 384, 230, 150));
        for y in (10..330).step_by(4) {
            let line: Vec<i32> = (230..380).map(|x| grey(&rows, 384, x, y)).collect();
            assert!(line.windows(2).all(|w| (w[0] - w[1]).abs() <= 2), "row {y}: {line:?}");
        }
        for x in (232..380).step_by(4) {
            let line: Vec<i32> = (10..330).map(|y| grey(&rows, 384, x, y)).collect();
            assert!(line.windows(2).all(|w| (w[0] - w[1]).abs() <= 2), "column {x}: {line:?}");
        }
        // A light standing on the top fades with its own falloff alone.
        let fairy = point(250.0, 150.0, 80.0, true);
        let mut plain = fairy;
        plain.shadows = false;
        let (cast, free) = (shot(&mut r, true, vec![fairy]), shot(&mut r, true, vec![plain]));
        for y in (60..240).step_by(2) {
            for x in (200..340).step_by(2) {
                let (a, b) = (grey(&cast, 384, x, y), grey(&free, 384, x, y));
                assert!((a - b).abs() <= 2, "light on the top, at {x},{y}: {a} vs {b}");
            }
        }
        // Under the sun a large top is evenly lit, and as bright as the floor.
        let img = shot(&mut r, true, vec![sun(150.0, 48.0)]);
        let open = grey(&img, 384, 40, 150);
        for y in (4..340).step_by(4) {
            for x in (236..380).step_by(4) {
                let v = grey(&img, 384, x, y);
                assert!((v - open).abs() <= 4, "sunlit top at {x},{y}: {v} vs {open}");
            }
        }
    }

    /// Uploads texture 21: a 16x24 picture of a figure, a solid column
    /// eight pixels wide with clear sides.
    fn figure(r: &mut Renderer) {
        let mut pixels = vec![0u8; 16 * 24 * 4];
        for y in 0..24 {
            for x in 4..12 {
                pixels[(y * 16 + x) * 4..][..4].copy_from_slice(&[200, 60, 60, 255]);
            }
        }
        r.apply(&Frame { uploads: vec![Upload { id: 21, width: 16, height: 24, pixels: Arc::new(pixels), scale: 1 }], ..Default::default() });
    }

    /// The figure of texture 21 standing with its feet at (x, y).
    fn caster(x: f32, y: f32) -> Caster {
        Caster { id: 0, tex: 21, src: [0.0, 0.0, 16.0, 24.0], feet: [x, y], size: [16.0, 24.0] }
    }

    #[test]
    fn a_torch_on_a_known_face_lights_that_face_and_the_floor_before_it() {
        let Some(mut r) = renderer() else { return };
        // A block two tiles tall stands out from a wall that is set back
        // on its right. The torch hangs on the block's upper row, near the
        // edge: the nearest way out of the wall is round that corner, not
        // down the face.
        let walls = vec![[40.0, 8.0, 32.0, 72.0], [72.0, 0.0, 56.0, 48.0]];
        let faces = vec![[40.0, 16.0, 32.0, 64.0], [72.0, 16.0, 56.0, 32.0]];
        let mut l = dim(vec![point(64.0, 32.0, 130.0, true)], walls);
        l.faces = Arc::new(faces);
        let img = lit_square(&mut r, 128, WHITE, &[], l);
        for (x, y, what) in [(52, 30, "the face beside the torch"), (56, 70, "the face below it"), (56, 96, "the floor before the block")] {
            assert!(grey(&img, 128, x, y) > 110, "{what}: {}", grey(&img, 128, x, y));
        }
        // The wall set back beside the block is behind the torch's face.
        assert!(grey(&img, 128, 80, 30) < 60, "the wall round the corner: {}", grey(&img, 128, 80, 30));
        // A face takes the light of the floor just in front of it: a light
        // level with a face's foot, off to the side, still catches it.
        let mut side = dim(vec![point(20.0, 82.0, 80.0, true)], vec![[40.0, 8.0, 32.0, 72.0]]);
        side.faces = Arc::new(vec![[40.0, 16.0, 32.0, 64.0]]);
        let img = lit_square(&mut r, 128, WHITE, &[], side);
        assert!(grey(&img, 128, 50, 60) > 90, "grazed face: {}", grey(&img, 128, 50, 60));
    }

    #[test]
    fn a_caster_has_a_soft_contact_shadow_under_its_feet() {
        let Some(mut r) = renderer() else { return };
        figure(&mut r);
        // The light is to the left: the shadow sits under the feet, nudged
        // a little to the right, and goes no further.
        let mut l = dim(vec![point(30.0, 64.0, 90.0, true)], vec![]);
        let bare = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.casters = vec![caster(70.0, 64.0)];
        let cast = lit_square(&mut r, 128, WHITE, &[], l.clone());
        let diff = |a: &[u8], b: &[u8], x: u32, y: u32| grey(a, 128, x, y) - grey(b, 128, x, y);
        assert!(diff(&bare, &cast, 72, 59) > 20, "under the feet: {}", diff(&bare, &cast, 72, 59));
        assert!(diff(&bare, &cast, 72, 59) > diff(&bare, &cast, 77, 59), "soft towards its edge");
        for (x, y, what) in [(60, 59, "towards the light"), (86, 59, "past its edge"), (72, 48, "above it"), (72, 70, "below it")] {
            assert!(diff(&bare, &cast, x, y).abs() <= 2, "{what}: {}", diff(&bare, &cast, x, y));
        }
        // A light too weak where the caster stands gives no shadow, nor
        // does one that casts none.
        let mut weak = dim(vec![point(30.0, 64.0, 44.0, true)], vec![]);
        let bare_w = lit_square(&mut r, 128, WHITE, &[], weak.clone());
        weak.casters = vec![caster(70.0, 64.0)];
        assert_eq!(lit_square(&mut r, 128, WHITE, &[], weak), bare_w);
        let mut plain = dim(vec![point(30.0, 64.0, 90.0, false)], vec![]);
        let bare_p = lit_square(&mut r, 128, WHITE, &[], plain.clone());
        plain.casters = vec![caster(70.0, 64.0)];
        assert_eq!(lit_square(&mut r, 128, WHITE, &[], plain), bare_p);
    }

    #[test]
    fn a_casters_shadow_stays_on_its_floor() {
        let Some(mut r) = renderer() else { return };
        figure(&mut r);
        // A wall right beside the feet: the shadow does not climb it.
        let wall = vec![[76.0, 40.0, 6.0, 48.0]];
        let mut l = dim(vec![point(30.0, 64.0, 90.0, true)], wall);
        let bare = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.casters = vec![caster(70.0, 64.0)];
        let cast = lit_square(&mut r, 128, WHITE, &[], l);
        assert!(grey(&bare, 128, 71, 59) - grey(&cast, 128, 71, 59) > 10, "before the wall");
        for x in [78, 80] {
            assert!((grey(&bare, 128, x, 59) - grey(&cast, 128, x, 59)).abs() <= 2, "on the wall at {x}");
        }
    }

    #[test]
    fn casters_have_contact_shadows_under_the_sun_and_in_a_shaft() {
        let Some(mut r) = renderer() else { return };
        figure(&mut r);
        let mut l = dim(vec![sun(0.0, 30.0)], vec![]);
        l.casters = vec![caster(70.0, 64.0)];
        let img = lit_square(&mut r, 128, WHITE, &[], l);
        let (shaded, open) = (grey(&img, 128, 71, 59), grey(&img, 128, 100, 59));
        assert!((open - 153).abs() <= 2, "open ground: {open}");
        assert!(shaded < open - 25, "under the feet: {shaded}");
        // In a wall's shade there is no sunlight left to take away.
        let mut l = dim(vec![sun(0.0, 30.0)], vec![[50.0, 30.0, 8.0, 70.0]]);
        l.casters = vec![caster(66.0, 64.0)];
        let img = lit_square(&mut r, 128, WHITE, &[], l);
        // In a wall's shade only the sky's light is left: a lighter one.
        let in_shade = grey(&img, 128, 67, 59);
        assert!(in_shade < SHADE - 5 && in_shade > SHADE - 30, "caster behind a wall: {in_shade}");
        // In a beam down the screen it sits under the feet too.
        let mut l = dim(vec![shaft(64.0, 16.0, 90.0)], vec![]);
        let bare = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.casters = vec![caster(64.0, 50.0)];
        let cast = lit_square(&mut r, 128, WHITE, &[], l);
        assert!(grey(&bare, 128, 64, 47) - grey(&cast, 128, 64, 47) > 20, "under the feet");
        assert!((grey(&bare, 128, 64, 62) - grey(&cast, 128, 64, 62)).abs() <= 2, "below it");
    }

    #[test]
    fn carried_light_is_not_shaded_by_its_carrier() {
        let Some(mut r) = renderer() else { return };
        figure(&mut r);
        // A light at the middle of a character.
        let mut l = dim(vec![point(64.0, 64.0, 60.0, true)], vec![]);
        let bare = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.casters = vec![caster(64.0, 76.0)];
        let cast = lit_square(&mut r, 128, WHITE, &[], l);
        assert_eq!(cast, bare);
    }

    #[test]
    fn bounce_spills_past_the_light_but_not_through_walls() {
        let Some(mut r) = renderer() else { return };
        let mut l = dim(vec![point(30.0, 64.0, 18.0, true)], vec![]);
        l.ambient = [0.0; 3];
        let direct = lit_square(&mut r, 128, WHITE, &[], l.clone());
        assert!(grey(&direct, 128, 30, 64) > 200 && grey(&direct, 128, 56, 64) == 0);
        l.bounce = 1.0;
        let open = lit_square(&mut r, 128, WHITE, &[], l.clone());
        // In the open most of it is lost into the distance.
        assert!(grey(&open, 128, 56, 64) >= 3, "just outside the radius: {}", grey(&open, 128, 56, 64));
        assert!(grey(&open, 128, 100, 64) >= 2, "further off: {}", grey(&open, 128, 100, 64));
        // Smooth: no steps from the coarse grid it is worked out on.
        let line: Vec<i32> = (50..124).map(|x| grey(&open, 128, x, 64)).collect();
        assert!(line.windows(2).all(|w| w[1] <= w[0] + 1 && w[0] - w[1] <= 3), "{line:?}");
        // A wall across the whole square keeps it on the light's side.
        l.occluders = Arc::new(vec![[62.0, -40.0, 6.0, 208.0]]);
        let shut = lit_square(&mut r, 128, WHITE, &[], l.clone());
        assert!(grey(&shut, 128, 56, 64) >= 3, "the light's side: {}", grey(&shut, 128, 56, 64));
        for x in [69, 72, 80, 100, 120] {
            assert!(grey(&shut, 128, x, 64) <= 1, "behind the wall at {x}: {}", grey(&shut, 128, x, 64));
        }
        // It takes the colour of what it bounces off.
        l.occluders = Arc::new(vec![]);
        let red = lit_square(&mut r, 128, [1.0, 0.2, 0.2], &[], l);
        let p = px(&red, 128, 56, 64);
        assert!(p[0] >= 3 * p[1].max(1), "tinted by the floor: {p:?}");
    }

    #[test]
    fn bounce_is_steady_as_the_view_scrolls() {
        let Some(mut r) = renderer() else { return };
        let walls = [[70.0, 20.0, 12.0, 60.0], [20.0, 100.0, 60.0, 9.0]];
        // Where a wall's edge itself crosses a pixel the picture changes, as
        // it should; everywhere else is judged.
        let on_edge = |x: u32, y: u32| {
            walls.iter().any(|w: &[f32; 4]| {
                let (dx, dy) = ((x as f32 - w[0] - w[2] / 2.0).abs() - w[2] / 2.0, (y as f32 - w[1] - w[3] / 2.0).abs() - w[3] / 2.0);
                dx.max(dy).abs() < 4.0
            })
        };
        let mut shots = Vec::new();
        for step in 0..=8 {
            let shift = step as f32 * 0.25;
            let mut l = dim(vec![point(40.0 + shift, 64.0, 26.0, true)], walls.to_vec());
            l.ambient = [0.0; 3];
            l.offset = [shift, 0.0];
            l.bounce = 1.0;
            shots.push(lit_square(&mut r, 128, WHITE, &[], l));
        }
        // Outside the light's reach everything is bounce. A quarter-pixel
        // scroll may move it by a level or two, never make it jump.
        for pair in shots.windows(2) {
            for y in 0..128 {
                for x in 0..128 {
                    let far = (x as f32 - 41.0).hypot(y as f32 - 64.0) > 30.0 && !on_edge(x, y);
                    let (a, b) = (grey(&pair[0], 128, x, y), grey(&pair[1], 128, x, y));
                    assert!(!far || (a - b).abs() <= 4, "at {x},{y}: {a} -> {b}");
                }
            }
        }
        // Two whole pixels on, the picture is the first one moved by two.
        for y in 0..128 {
            for x in 0..126 {
                let (a, b) = (grey(&shots[0], 128, x, y), grey(&shots[8], 128, x + 2, y));
                assert!(on_edge(x, y) || (a - b).abs() <= 3, "at {x},{y}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn relief_follows_the_art_and_the_light() {
        let Some(mut r) = renderer() else { return };
        // A brighter bar; the light rakes across it from the left.
        let bar = [Quad::solid([60.0, 0.0, 8.0, 128.0], [0.8, 0.8, 0.8, 1.0], [0.0, 0.0, 128.0, 128.0])];
        let mut low = point(20.0, 64.0, 200.0, false);
        low.height = 8.0;
        let mut l = dim(vec![low], vec![]);
        let flat = lit_square(&mut r, 128, [0.5; 3], &bar, l.clone());
        l.relief = 1.0;
        let raked = lit_square(&mut r, 128, [0.5; 3], &bar, l.clone());
        assert!(grey(&raked, 128, 60, 64) > grey(&flat, 128, 60, 64) + 8, "the edge facing the light");
        assert!(grey(&raked, 128, 67, 64) + 8 < grey(&flat, 128, 67, 64), "the edge facing away");
        for x in [40, 63, 64, 100] {
            assert!((grey(&raked, 128, x, 64) - grey(&flat, 128, x, 64)).abs() <= 1, "flat art at {x}");
        }
        // The same light high above lights the edges almost flatly.
        l.lights[0].height = 400.0;
        let high = lit_square(&mut r, 128, [0.5; 3], &bar, l.clone());
        let (a, b) = (grey(&raked, 128, 60, 64) - grey(&flat, 128, 60, 64), grey(&high, 128, 60, 64) - grey(&flat, 128, 60, 64));
        assert!(b * 3 < a, "raking {a}, high {b}");
        // The default strength is subtle.
        l.lights[0].height = 32.0;
        l.relief = 0.3;
        let subtle = lit_square(&mut r, 128, [0.5; 3], &bar, l);
        let change = (0..128).map(|x| (grey(&subtle, 128, x, 64) - grey(&flat, 128, x, 64)).abs()).max().unwrap();
        assert!(change > 2 && change < 40, "{change}");
    }

    #[test]
    fn contact_darkens_lit_floor_next_to_walls_only() {
        let Some(mut r) = renderer() else { return };
        let mut l = dim(vec![point(30.0, 64.0, 100.0, false)], vec![[60.0, 0.0, 8.0, 128.0]]);
        let off = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.contact = 1.0;
        let on = lit_square(&mut r, 128, WHITE, &[], l.clone());
        assert!(grey(&on, 128, 57, 64) + 40 < grey(&off, 128, 57, 64), "at the wall's foot");
        assert!(grey(&on, 128, 57, 64) >= 25, "never below the ambient level");
        for x in [30, 44, 64, 90] {
            assert_eq!(grey(&on, 128, x, 64), grey(&off, 128, x, 64), "away from the foot, and on the wall, at {x}");
        }
        let fade: Vec<i32> = (45..60).map(|x| grey(&off, 128, x, 64) - grey(&on, 128, x, 64)).collect();
        assert!(fade.windows(2).all(|w| w[1] >= w[0] - 1 && w[1] - w[0] < 40), "{fade:?}");
        // With no light there is nothing to darken.
        l.lights.clear();
        let unlit = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.contact = 0.0;
        assert_eq!(unlit, lit_square(&mut r, 128, WHITE, &[], l));
    }

    #[test]
    fn bloom_spreads_from_overbright_pixels_only() {
        let Some(mut r) = renderer() else { return };
        // A white flame on black ground, in its own strong light.
        let flame = [Quad::solid([60.0, 60.0, 6.0, 6.0], [1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 128.0, 128.0])];
        let mut strong = point(63.0, 63.0, 30.0, false);
        strong.intensity = 2.0;
        let mut l = dim(vec![strong], vec![]);
        let off = lit_square(&mut r, 128, [0.0; 3], &flame, l.clone());
        l.bloom = 1.0;
        let on = lit_square(&mut r, 128, [0.0; 3], &flame, l.clone());
        assert_eq!(grey(&off, 128, 70, 63), 0);
        assert!(grey(&on, 128, 70, 63) >= 12, "next to the flame: {}", grey(&on, 128, 70, 63));
        let halo: Vec<i32> = (66..110).map(|x| grey(&on, 128, x, 63)).collect();
        assert!(halo.windows(2).all(|w| w[1] <= w[0] + 1), "{halo:?}");
        assert!(grey(&on, 128, 120, 120) == 0, "far away");
        // A dimly lit flame does not bloom.
        l.lights[0].intensity = 0.4;
        let a = lit_square(&mut r, 128, [0.0; 3], &flame, l.clone());
        l.bloom = 0.0;
        assert_eq!(a, lit_square(&mut r, 128, [0.0; 3], &flame, l));
        // Nor does an evenly lit day map, bright art included.
        let pale = [Quad::solid([20.0, 20.0, 40.0, 40.0], [0.95, 0.95, 0.9, 1.0], [0.0, 0.0, 128.0, 128.0])];
        let mut day = Lighting { lights: vec![sun(45.0, 20.0)], bloom: 1.0, ..Default::default() };
        day.lights[0].intensity = 0.05;
        let a = lit_square(&mut r, 128, [0.6, 0.7, 0.5], &pale, day.clone());
        day.bloom = 0.0;
        assert_eq!(a, lit_square(&mut r, 128, [0.6, 0.7, 0.5], &pale, day));
    }

    #[test]
    fn exposure_scales_light_and_grading_is_exact_at_one() {
        let Some(mut r) = renderer() else { return };
        let mut weak = point(64.0, 64.0, 60.0, false);
        weak.intensity = 0.3;
        let mut l = dim(vec![weak], vec![]);
        let one = lit_square(&mut r, 128, WHITE, &[], l.clone());
        l.exposure = 2.0;
        let two = lit_square(&mut r, 128, WHITE, &[], l.clone());
        assert!((grey(&one, 128, 64, 64) - 102).abs() <= 2 && (grey(&two, 128, 64, 64) - 178).abs() <= 2);
        assert_eq!(grey(&one, 128, 2, 2), grey(&two, 128, 2, 2), "ambient is not exposed");
        // Saturation and contrast.
        let rust = [0.8, 0.4, 0.2];
        let plain = Lighting { ambient: [1.0; 3], ..Default::default() };
        let grey_out = lit_square(&mut r, 128, rust, &[], Lighting { saturation: 0.0, ..plain.clone() });
        let p = px(&grey_out, 128, 64, 64);
        assert!(p[0].abs_diff(p[1]) <= 1 && p[1].abs_diff(p[2]) <= 1 && p[0].abs_diff(127) <= 2, "{p:?}");
        let vivid = lit_square(&mut r, 128, rust, &[], Lighting { saturation: 1.5, ..plain.clone() });
        let p = px(&vivid, 128, 64, 64);
        assert!(p[0] > 204 && p[2] < 51, "{p:?}");
        let hard = lit_square(&mut r, 128, [0.25, 0.5, 0.7], &[], Lighting { contrast: 1.5, ..plain.clone() });
        let p = px(&hard, 128, 64, 64);
        assert!(p[0].abs_diff(32) <= 1 && p[1].abs_diff(128) <= 1 && p[2] > 185, "{p:?}");
        // With no lights, full ambient and no grade, every effect switched
        // on still leaves the picture exactly as drawn.
        let bars: Vec<Quad> = (0..16)
            .map(|i| Quad::solid([i as f32 * 8.0, 0.0, 5.0, 128.0], [i as f32 / 15.0, 0.3, 1.0 - i as f32 / 15.0, 1.0], [0.0, 0.0, 128.0, 128.0]))
            .collect();
        let everything = Lighting {
            glow: 1.0,
            bounce: 1.0,
            bloom: 1.0,
            relief: 1.0,
            contact: 1.0,
            exposure: 3.0,
            time: 99.0,
            occluders: Arc::new(vec![[30.0, 30.0, 20.0, 20.0]]),
            casters: vec![caster(70.0, 78.0)],
            ..plain
        };
        let lit = lit_square(&mut r, 128, rust, &bars, everything);
        let full = [0.0, 0.0, 128.0, 128.0];
        let mut cmds = vec![Cmd::Quad(Quad::solid(full, [rust[0], rust[1], rust[2], 1.0], full))];
        cmds.extend(bars.into_iter().map(Cmd::Quad));
        let f = Frame { width: 128, height: 128, cmds, brightness: 1.0, ..Default::default() };
        r.draw(&f, &f.cmds, (128, 128));
        assert_eq!(lit, r.read_composited(128, 128, None, 1.0));
    }

    #[test]
    fn shaft_air_glows_with_dust_that_depends_only_on_time() {
        let Some(mut r) = renderer() else { return };
        let mut l = dim(vec![shaft(64.0, 30.0, 90.0)], vec![]);
        let none = lit_square(&mut r, 128, [0.0; 3], &[], l.clone());
        assert_eq!(grey(&none, 128, 64, 60), 0, "black floor shows no light without glow");
        l.glow = 1.0;
        l.time = 10.0;
        let a = lit_square(&mut r, 128, [0.0; 3], &[], l.clone());
        assert!(grey(&a, 128, 64, 60) >= 20, "the beam shows in the air: {}", grey(&a, 128, 64, 60));
        assert!(grey(&a, 128, 64, 24) >= 20, "and between the pane and the sill: {}", grey(&a, 128, 64, 24));
        assert!(grey(&a, 128, 20, 60) <= 6, "hardly beside it: {}", grey(&a, 128, 20, 60));
        assert_eq!(a, lit_square(&mut r, 128, [0.0; 3], &[], l.clone()), "the same time gives the same dust");
        l.time = 400.0;
        let b = lit_square(&mut r, 128, [0.0; 3], &[], l);
        let moved = (0..128 * 128).filter(|i| a[i * 4] != b[i * 4]).count();
        assert!(moved > 10 && moved < 1500, "dust drifts: {moved} pixels changed");
        // Specks are sparse: most of the beam is the even haze.
        let specks = (40..110).filter(|y| grey(&a, 128, 64, *y) > grey(&a, 128, 64, y - 1).min(grey(&a, 128, 64, y + 1)) + 25).count();
        assert!(specks < 12, "{specks}");
    }

    #[test]
    fn lighting_changes_nothing_outside_its_clip() {
        let Some(mut r) = renderer() else { return };
        let mut strong = point(64.0, 64.0, 80.0, true);
        strong.intensity = 2.0;
        let l = Lighting {
            clip: [32.0, 40.0, 64.0, 48.0],
            glow: 1.0,
            bounce: 1.0,
            bloom: 1.0,
            relief: 1.0,
            contact: 1.0,
            saturation: 0.5,
            contrast: 1.3,
            casters: vec![caster(80.0, 68.0)],
            ..dim(vec![strong, sun(30.0, 40.0), shaft(50.0, 44.0, 90.0)], vec![[60.0, 70.0, 20.0, 10.0]])
        };
        for scale in [1, 3] {
            let full = [0.0, 0.0, 128.0, 128.0];
            let ground = Quad::solid(full, [0.9, 0.6, 0.3, 1.0], full);
            let f = Frame {
                width: 128,
                height: 128,
                cmds: vec![Cmd::Quad(ground), Cmd::Lighting(l.clone())],
                brightness: 1.0,
                ..Default::default()
            };
            let n = 128 * scale;
            r.draw(&f, &f.cmds, (n, n));
            let img = r.read_composited(n, n, None, 1.0);
            let bare = Frame { cmds: f.cmds[..1].to_vec(), ..f.clone_cmds() };
            r.draw(&bare, &bare.cmds, (n, n));
            let unlit = px(&r.read_composited(n, n, None, 1.0), n, 0, 0);
            let mut changed = 0;
            for y in 0..n {
                for x in 0..n {
                    let inside = x >= 32 * scale && x < 96 * scale && y >= 40 * scale && y < 88 * scale;
                    if !inside {
                        assert_eq!(px(&img, n, x, y), unlit, "outside the clip at {x},{y}");
                    } else if px(&img, n, x, y) != unlit {
                        changed += 1;
                    }
                }
            }
            assert!(changed > 60 * 44 * scale * scale, "the clip is lit");
        }
    }

    fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) {
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(rgba).unwrap();
    }

    fn noise(x: u32, y: u32, seed: u32) -> f32 {
        let mut n = x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ seed.wrapping_mul(2246822519);
        n = (n ^ (n >> 13)).wrapping_mul(1274126177);
        ((n ^ (n >> 16)) & 0xffff) as f32 / 65535.0
    }

    /// A 64x64 texture: `brick` courses, or a 2x2 checker of stone slabs.
    fn tiles(brick: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..64u32 {
            for x in 0..64u32 {
                let n = noise(x, y, brick as u32) - 0.5;
                let rgb = if brick {
                    let row = y / 8;
                    let bx = (x + (row % 2) * 8) % 16;
                    let mortar = y % 8 == 7 || bx == 15;
                    let tint = noise(row, (x + (row % 2) * 8) / 16, 7) * 0.12;
                    if mortar { [0.3, 0.29, 0.28] } else { [0.56 + tint + n * 0.06, 0.44 + tint + n * 0.05, 0.38 + n * 0.05] }
                } else {
                    let dark = (x / 32 + y / 32) % 2 == 1;
                    let edge = x % 32 == 0 || y % 32 == 0;
                    let chip = noise(x / 3, y / 2, 3) > 0.93;
                    let v = if dark { 0.5 } else { 0.64 } - if edge { 0.16 } else { 0.0 } - if chip { 0.07 } else { 0.0 };
                    [v + n * 0.05, v * 0.95 + n * 0.05, v * 0.86 + n * 0.05]
                };
                out.extend(rgb.iter().map(|c: &f32| (c.clamp(0.0, 1.0) * 255.0) as u8));
                out.push(255);
            }
        }
        out
    }

    /// A room with a divider, a pillar, a window, a torch, a brazier and a
    /// character, or the same walls outdoors under the sun. Returns the
    /// frame; `tune` adjusts the lighting.
    fn demo(sun: bool, tune: impl Fn(&mut Lighting)) -> Frame {
        let (w, h) = (480.0, 352.0);
        let full = [0.0, 0.0, w, h];
        let mut cmds = Vec::new();
        let mut floor = Quad::image(1, [0.0, 0.0, 64.0, 64.0], full, full);
        floor.wrap = Some([0.0, 0.0]);
        cmds.push(Cmd::Quad(floor));
        // Walls as x, y, w, h and how much of the lower edge is face.
        let walls: [([f32; 4], f32); 6] = [
            ([0.0, 0.0, w, 96.0], 32.0),
            ([0.0, 64.0, 32.0, 256.0], 0.0),
            ([448.0, 64.0, 32.0, 256.0], 0.0),
            ([0.0, 320.0, w, 32.0], 0.0),
            ([304.0, 64.0, 32.0, 160.0], 32.0),
            ([192.0, 176.0, 32.0, 64.0], 32.0),
        ];
        for (r, face) in walls {
            cmds.push(Cmd::Quad(Quad::solid([r[0], r[1], r[2], r[3] - face], [0.2, 0.19, 0.22, 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([r[0] + 2.0, r[1] + 2.0, r[2] - 4.0, r[3] - face - 4.0], [0.26, 0.25, 0.28, 1.0], full)));
            if face > 0.0 {
                let mut q = Quad::image(2, [0.0, 0.0, 64.0, 64.0], [r[0], r[1] + r[3] - face, r[2], face], full);
                q.wrap = Some([0.0, 0.0]);
                cmds.push(Cmd::Quad(q));
            }
        }
        let mut lights = Vec::new();
        if sun {
            lights.push(Light {
                id: 1,
                color: [1.0, 0.95, 0.85],
                intensity: 0.75,
                cone: [70f32.to_radians(), 0.0, 0.0],
                shadows: true,
                radius: 56.0,
                kind: LightKind::Sun,
                ..Default::default()
            });
        } else {
            // The window: frame, glass, and its light.
            cmds.push(Cmd::Quad(Quad::solid([98.0, 66.0, 28.0, 28.0], [0.25, 0.2, 0.16, 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([100.0, 68.0, 24.0, 24.0], [0.62, 0.74, 0.86, 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([111.0, 68.0, 2.0, 24.0], [0.25, 0.2, 0.16, 1.0], full)));
            lights.push(Light {
                id: 1,
                pos: [112.0, 96.0],
                radius: 170.0,
                color: [0.8, 0.88, 1.0],
                intensity: 1.15,
                cone: [102f32.to_radians(), 0.0, 0.0],
                shadows: true,
                kind: LightKind::Shaft { half_width: 12.0, glass: 24.0, rise: 4.0, spread: 0.12 },
                height: 96.0,
                ..Default::default()
            });
            // A torch on the far wall, with its flame.
            cmds.push(Cmd::Quad(Quad::solid([398.0, 84.0, 4.0, 8.0], [0.3, 0.2, 0.1, 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([397.0, 76.0, 6.0, 8.0], [1.0, 0.8, 0.45, 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([398.0, 78.0, 4.0, 5.0], [1.0, 0.97, 0.8, 1.0], full)));
            lights.push(Light {
                id: 2,
                pos: [400.0, 82.0],
                radius: 170.0,
                color: [1.0, 0.62, 0.3],
                intensity: 1.25,
                shadows: true,
                size: 5.0,
                height: 40.0,
                ..Default::default()
            });
            // A brazier on the floor.
            cmds.push(Cmd::Quad(Quad::solid([82.0, 270.0, 12.0, 8.0], [0.25, 0.2, 0.18, 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([85.0, 264.0, 6.0, 7.0], [1.0, 0.85, 0.5, 1.0], full)));
            lights.push(Light {
                id: 3,
                pos: [88.0, 270.0],
                radius: 120.0,
                color: [1.0, 0.55, 0.25],
                intensity: 1.0,
                shadows: true,
                size: 6.0,
                height: 12.0,
                ..Default::default()
            });
        }
        // Characters, standing on tile centres (cx, cy).
        let mut casters = Vec::new();
        for (cx, cy, rgb) in [(152.0, 272.0, [0.7, 0.25, 0.25]), (144.0, 176.0, [0.3, 0.5, 0.7]), (400.0, 208.0, [0.4, 0.65, 0.35])] {
            cmds.push(Cmd::Quad(Quad::solid([cx - 8.0, cy - 14.0, 16.0, 26.0], [rgb[0], rgb[1], rgb[2], 1.0], full)));
            cmds.push(Cmd::Quad(Quad::solid([cx - 6.0, cy - 22.0, 12.0, 10.0], [0.85, 0.7, 0.6, 1.0], full)));
            casters.push(Caster { id: 0, tex: 21, src: [0.0, 0.0, 16.0, 24.0], feet: [cx, cy + 12.0], size: [16.0, 26.0] });
        }
        let mut l = Lighting {
            ambient: if sun { [0.55, 0.58, 0.68] } else { [0.1, 0.11, 0.16] },
            glow: 0.35,
            shadow_length: 0.6,
            clip: full,
            occluders: Arc::new(walls.iter().map(|w| w.0).collect()),
            lights,
            casters,
            bounce: 0.5,
            bloom: 0.3,
            relief: 0.3,
            contact: 0.35,
            time: 40.0,
            ..Default::default()
        };
        tune(&mut l);
        cmds.push(Cmd::Lighting(l));
        // Something drawn after the lighting.
        cmds.push(Cmd::Quad(Quad::solid([8.0, 328.0, 60.0, 16.0], [0.1, 0.1, 0.3, 1.0], full)));
        let mut f = Frame { width: w as u32, height: h as u32, cmds, brightness: 1.0, ..Default::default() };
        f.uploads.push(Upload { id: 1, width: 64, height: 64, pixels: Arc::new(tiles(false)), scale: 1 });
        f.uploads.push(Upload { id: 2, width: 64, height: 64, pixels: Arc::new(tiles(true)), scale: 1 });
        f
    }

    /// Writes pictures of the demo scenes for a person to look at:
    /// `cargo test -p rgx-gfx lighting_demo -- --ignored`. `RGX_DEMO_DIR`
    /// says where (default: the system's temporary directory) and
    /// `RGX_DEMO_SCALE` how large.
    #[test]
    #[ignore]
    fn lighting_demo() {
        let Some(mut r) = renderer() else { return };
        let dir = std::env::var("RGX_DEMO_DIR").unwrap_or_else(|_| std::env::temp_dir().display().to_string());
        // Output pixels per two logical pixels: 4 is double size, 9 is 4.5x.
        let scale: u32 = std::env::var("RGX_DEMO_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(4);
        let unlit = |l: &mut Lighting| {
            l.lights.clear();
            l.ambient = [1.0; 3];
        };
        let direct = |l: &mut Lighting| {
            (l.bounce, l.bloom, l.relief, l.contact, l.glow) = (0.0, 0.0, 0.0, 0.0, 0.0);
            l.casters.clear();
        };
        let shots: [(&str, Frame); 4] = [
            ("gfx_demo", demo(false, |_| {})),
            ("gfx_demo_sun", demo(true, |_| {})),
            ("gfx_demo_unlit", demo(false, unlit)),
            ("gfx_demo_direct", demo(false, direct)),
        ];
        for (name, f) in shots {
            r.apply(&f);
            let (w, h) = (f.width * scale / 2, f.height * scale / 2);
            r.draw(&f, &f.cmds, (w, h));
            save_png(&format!("{dir}/{name}.png"), w, h, &r.read_composited(w, h, None, 1.0));
        }
    }

    /// Prints what lighting costs at 4K: `cargo test -p rgx-gfx --release
    /// lighting_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn lighting_cost_at_4k() {
        let Some(mut r) = renderer() else { return };
        let (lw, lh) = (854.0, 480.0);
        let full = [0.0, 0.0, lw, lh];
        let ground = Cmd::Quad(Quad::solid(full, [0.8, 0.7, 0.6, 1.0], full));
        let mut lights = Vec::new();
        for i in 0..64 {
            let mut l = point((i % 8) as f32 * 110.0 + 40.0, (i / 8) as f32 * 60.0 + 30.0, 160.0, true);
            l.id = i + 1;
            lights.push(l);
        }
        let walls: Vec<[f32; 4]> = (0..200).map(|i| [(i % 20) as f32 * 43.0, (i / 20) as f32 * 48.0, 32.0, 16.0]).collect();
        let mut light = lighting(lights, walls, 0.0);
        if let Cmd::Lighting(l) = &mut light {
            l.clip = full;
            l.shadow_length = 0.6;
        }
        let plain = Frame { width: 854, height: 480, cmds: vec![ground.clone()], brightness: 1.0, ..Default::default() };
        let lit = Frame { width: 854, height: 480, cmds: vec![ground, light], brightness: 1.0, ..Default::default() };
        let size = (3840, 2160);
        let mut time = |f: &Frame| {
            r.draw(f, &f.cmds, size);
            r.device.poll(wgpu::Maintain::Wait);
            let start = std::time::Instant::now();
            for _ in 0..30 {
                r.draw(f, &f.cmds, size);
                r.device.poll(wgpu::Maintain::Wait);
            }
            start.elapsed().as_secs_f64() * 1000.0 / 30.0
        };
        let mut rich = lit.clone_cmds();
        if let Some(Cmd::Lighting(l)) = rich.cmds.last_mut() {
            (l.glow, l.bounce, l.bloom, l.relief, l.contact) = (0.35, 0.5, 0.3, 0.3, 0.35);
            l.casters = (0..24).map(|i| caster((i % 8) as f32 * 100.0 + 60.0, (i / 8) as f32 * 150.0 + 70.0)).collect();
            l.lights.push(sun(70.0, 48.0));
            for i in 0..6 {
                l.lights.push(shaft(i as f32 * 140.0 + 70.0, 48.0, 100.0));
            }
        }
        let (a, b, c) = (time(&plain), time(&lit), time(&rich));
        eprintln!("4K frame: {a:.2} ms without lighting, {b:.2} ms with 64 shadowed lights and 200 occluders,");
        eprintln!("{c:.2} ms with a sun, 6 shafts, 24 casters, bounce, bloom, relief, contact and glow as well");
    }
}
