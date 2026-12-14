//! GPU side of [`Lighting`]: occluder distance fields, a light map with
//! indirect light added, bloom, and the pass that writes the lit and graded
//! image over the scene drawn so far. The shading itself is all in
//! `lighting.wgsl`.
//!
//! Nothing here is created until the first frame that has lighting, so
//! frames without it cost nothing.

use crate::scene::{attenuation, Caster, Light, LightKind, Lighting, TexId};

const FIELD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Distance-field range in logical pixels: how far from a wall the field is
/// exact. Shadow rays step at most this far at once.
const SDF_RANGE: f32 = 48.0;
/// The distance field covers the screen and up to this many pixels around
/// it, so walls just off screen still cast their shadows onto it.
const MAX_MARGIN: u32 = 192;
/// How far around the screen the bounce is worked out, in logical pixels:
/// lights are drawn into this margin too, and the distance field covers
/// it. A multiple of `BOUNCE_CELL`.
const WIDE: u32 = 384;
const LIGHT_FLOATS: usize = 24;
const OCCLUDER_FLOATS: usize = 4;
/// Numbers in the shader's globals.
const GLOBALS: usize = 56;
/// A light's numbers followed by twelve for one caster's shadow in it.
const CAST_FLOATS: usize = LIGHT_FLOATS + 12;
/// How many lights a caster throws a shadow in at most.
const CAST_LIGHTS: usize = 2;
/// The height in pixels beyond which a caster's shadow gets no longer.
const CAST_TALL: f32 = 36.0;
/// Logical pixels per bounce texel. Must match `CELL` in the shader.
const BOUNCE_CELL: u32 = 4;
/// Tap spacings of the bounce blur, in bounce texels, in the order run.
const BOUNCE_STEPS: [u32; 7] = [64, 32, 16, 8, 4, 2, 1];
/// The same for the light spread over wall tops, which goes less far.
/// Adding 256 tells the shader that walls do not stand in its way.
const TOP_STEPS: [u32; 5] = [256 + 16, 256 + 8, 256 + 4, 256 + 2, 256 + 1];
/// Bloom targets: logical resolution, then five halvings.
const BLOOM_LEVELS: usize = 6;

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    w: u32,
    h: u32,
}

fn target(device: &wgpu::Device, format: wgpu::TextureFormat, w: u32, h: u32) -> Target {
    let (w, h) = (w.max(1), h.max(1));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lighting"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    Target { texture, view, w, h }
}

/// What a set of targets was built for.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    out: (u32, u32),
    logical: (u32, u32),
    map_scale: u32,
    margin: u32,
    bounce: bool,
    bloom: bool,
}

/// The textures of one output size, and the bind group each pass reads.
struct Set {
    key: Key,
    field: Target,
    map: Target,
    air: Target,
    copy: Target,
    /// Two targets the floor's light is spread between, then two for the
    /// wall tops', then the lights drawn at their resolution over the
    /// screen and its margin.
    bounce: Option<[Target; 5]>,
    bloom: Vec<Target>,
    light_bind: wgpu::BindGroup,
    apply_bind: wgpu::BindGroup,
    bounce_src_bind: wgpu::BindGroup,
    /// Reading each bounce target.
    bounce_binds: Vec<wgpu::BindGroup>,
    /// Reading the two finished ones: target 1 for floor, 2 for tops.
    bounce_add_bind: wgpu::BindGroup,
    bloom_pre_bind: wgpu::BindGroup,
    /// Reading each bloom level.
    bloom_binds: Vec<wgpu::BindGroup>,
}

pub(crate) struct LightPass {
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    /// The same numbers for the pass that draws lights into the margin.
    wide_globals: wgpu::Buffer,
    wide_bind: wgpu::BindGroup,
    wide_pipe: wgpu::RenderPipeline,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    sdf_pipe: wgpu::RenderPipeline,
    light_pipe: wgpu::RenderPipeline,
    pane_pipe: wgpu::RenderPipeline,
    cast_pipe: wgpu::RenderPipeline,
    bounce_src_pipe: wgpu::RenderPipeline,
    bounce_blur_pipe: wgpu::RenderPipeline,
    bounce_add_pipe: wgpu::RenderPipeline,
    bloom_pre_pipe: wgpu::RenderPipeline,
    bloom_down_pipe: wgpu::RenderPipeline,
    bloom_up_pipe: wgpu::RenderPipeline,
    apply_pipe: wgpu::RenderPipeline,
    set: Option<Set>,
    /// Bound wherever a pass does not read a texture.
    empty: Target,
    /// Only ever grows, so a flickering light does not resize the field.
    margin: u32,
    instances: wgpu::Buffer,
    capacity: u64,
    data: Vec<f32>,
    lit: Vec<f32>,
    panes: Vec<(u32, TexId)>,
    /// The shadows of casters, one instance each, and whose picture each is.
    cast_buffer: wgpu::Buffer,
    cast_capacity: u64,
    cast_data: Vec<f32>,
    cast_tex: Vec<TexId>,
}

/// Light map texels per logical pixel. Light is smooth, so twice the game's
/// resolution is indistinguishable from full output resolution while
/// costing a fraction at 4K.
pub(crate) fn map_scale(out_per_logical: f32) -> u32 {
    if out_per_logical >= 2.0 {
        2
    } else {
        1
    }
}

/// A light's numbers for the shader, or `None` when it cannot reach `area`.
/// `masked`: a texture shapes its pane.
fn light_floats(light: &Light, area: [f32; 4], masked: bool) -> Option<[f32; LIGHT_FLOATS]> {
    let [ax, ay, aw, ah] = area;
    let r = light.radius;
    if light.intensity <= 0.0 || (r <= 0.0 && light.kind != LightKind::Sun) {
        return None;
    }
    let [x, y] = light.pos;
    let dir = [light.cone[0].cos(), light.cone[0].sin()];
    // The area the light can touch, its shape, and its extra numbers.
    let (bounds, kind, c, f) = match light.kind {
        LightKind::Point => {
            let c = if light.cone[1] > 0.0 && light.cone[1] < std::f32::consts::PI {
                let half = light.cone[1];
                let soft = light.cone[2].max(0.01);
                let outer = (half + soft * 0.5).min(std::f32::consts::PI);
                let inner = (half - soft * 0.5).max(0.0);
                [dir[0], dir[1], outer.cos(), inner.cos()]
            } else {
                [1.0, 0.0, -2.0, -1.9]
            };
            ([x - r, y - r, x + r, y + r], 0.0, c, [0.0; 4])
        }
        LightKind::Shaft { half_width, glass, rise, spread } => {
            let (hw, spread) = (half_width.max(0.0), spread.max(0.0));
            let (glass, rise) = (glass.max(0.0), rise.max(0.0));
            // The diffuse glow around the sill reaches further than the
            // beam and the pane.
            let m = (r * 1.8 + hw + 4.0).max(rise + glass + 80.0);
            let bounds = [x - m, y - m, x + m, y + m];
            (bounds, 1.0, [dir[0], dir[1], hw, spread], [glass, rise, light.pane_width, masked as u32 as f32])
        }
        LightKind::Sun => ([ax, ay, ax + aw, ay + ah], 2.0, [dir[0], dir[1], 0.0, 0.0], [0.0; 4]),
    };
    if bounds[2] < ax || bounds[3] < ay || bounds[0] > ax + aw || bounds[1] > ay + ah {
        return None;
    }
    let mut out = [0.0; LIGHT_FLOATS];
    out[0..4].copy_from_slice(&[x, y, r, light.intensity]);
    out[4..8].copy_from_slice(&[light.color[0], light.color[1], light.color[2], light.falloff]);
    out[8..12].copy_from_slice(&c);
    out[12..16].copy_from_slice(&[light.shadows as u32 as f32, light.size, kind, light.height.max(0.0)]);
    out[16..20].copy_from_slice(&bounds);
    out[20..24].copy_from_slice(&f);
    Some(out)
}

/// Whether a texture shapes the pane of `light`.
fn masked(light: &Light, has_pane: &dyn Fn(TexId) -> bool) -> bool {
    matches!(light.kind, LightKind::Shaft { glass, .. } if glass > 0.0) && light.pane != 0 && light.pane_width > 0.0 && has_pane(light.pane)
}

/// Packs the lights that can reach `area` into `out`. Returns how many, and
/// how far back the longest shadow ray looks. `panes` gets, for each packed
/// shaft whose pane is shaped by a texture `has_pane` knows, its place
/// among the packed lights and that texture.
pub(crate) fn pack_lights(
    l: &Lighting,
    area: [f32; 4],
    has_pane: &dyn Fn(TexId) -> bool,
    out: &mut Vec<f32>,
    panes: &mut Vec<(u32, TexId)>,
) -> (u32, f32) {
    out.clear();
    panes.clear();
    let mut lights = 0;
    let mut reach: f32 = 0.0;
    for light in &l.lights {
        let masked = masked(light, has_pane);
        let Some(floats) = light_floats(light, area, masked) else { continue };
        if light.shadows {
            reach = reach.max(if matches!(light.kind, LightKind::Shaft { .. }) { light.radius * 1.8 } else { light.radius });
        }
        if masked {
            panes.push((lights, light.pane));
        }
        out.extend_from_slice(&floats);
        lights += 1;
    }
    (lights, reach)
}

/// The shadow one caster throws in one light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cast {
    /// From the feet to the shadow's tip.
    pub lay: [f32; 2],
    /// How much of the light the shadow takes away, 0..1.
    pub strength: f32,
    /// How strongly the light lights the caster; the strongest lights are
    /// the ones it throws shadows in.
    pub score: f32,
}

/// The shadow `c` throws in `light`, or `None` when the light casts no
/// shadows, carries no weight where `c` stands, or is carried by `c`.
/// A shadow is short under a high or near light and longer further from
/// it, never much longer than the caster is tall.
pub(crate) fn cast_of(light: &Light, c: &Caster) -> Option<Cast> {
    if !light.shadows || light.intensity <= 0.0 {
        return None;
    }
    let luma = 0.299 * light.color[0] + 0.587 * light.color[1] + 0.114 * light.color[2];
    let (w, h) = (c.size[0], c.size[1]);
    // What a shadow's length goes by: large pictures do not throw huge ones.
    let tall = h.min(CAST_TALL);
    let dir = [light.cone[0].cos(), light.cone[0].sin()];
    let weight = |score: f32| ((score - 0.04) / 0.12).clamp(0.0, 1.0);
    match light.kind {
        LightKind::Point => {
            let v = [c.feet[0] - light.pos[0], c.feet[1] - light.pos[1]];
            let d = v[0].hypot(v[1]);
            // A light at the caster's body is one it carries.
            let body = v[0].hypot(v[1] - h * 0.5);
            if d < 1.0 || body < w.max(h) * 0.6 || light.radius <= 0.0 {
                return None;
            }
            let mut score = attenuation(d / light.radius, light.falloff) * light.intensity * luma;
            if light.cone[1] > 0.0 && light.cone[1] < std::f32::consts::PI {
                let off = (v[1].atan2(v[0]) - light.cone[0]).rem_euclid(std::f32::consts::TAU);
                let off = off.min(std::f32::consts::TAU - off);
                score *= ((light.cone[1] + light.cone[2] * 0.5 - off) / light.cone[2].max(0.01)).clamp(0.0, 1.0);
            }
            let len = tall * (d / (light.height.max(0.0) + tall)).clamp(0.25, 1.25);
            (score > 0.04).then(|| Cast { lay: [v[0] / d * len, v[1] / d * len], strength: 0.9 * weight(score), score })
        }
        LightKind::Shaft { half_width, rise, spread, .. } => {
            // Only inside the beam, as the shader lays it out.
            let o = [c.feet[0] - light.pos[0], c.feet[1] - light.pos[1]];
            let (t, a) = if dir[1].abs() >= dir[0].abs() {
                let t = o[1] / dir[1];
                (t, o[0] - t.max(0.0) * dir[0])
            } else {
                let t = o[0] / dir[0];
                (t, o[1] - t.max(0.0) * dir[1])
            };
            let len = light.radius.max(1.0);
            let gap = (rise.max(0.0) * 0.5).min(len * 0.5);
            if t < gap - 8.0 || t >= len || a.abs() > half_width + spread.max(0.0) * t + w * 0.5 {
                return None;
            }
            let score = attenuation((t - gap).max(0.0) / (len - gap), light.falloff) * light.intensity * luma;
            (score > 0.04).then(|| Cast { lay: [dir[0] * tall * 0.8, dir[1] * tall * 0.8], strength: 0.9 * weight(score), score })
        }
        LightKind::Sun => {
            let len = tall * (light.radius / 48.0).clamp(0.3, 1.4);
            let score = light.intensity * luma;
            (score > 0.04).then(|| Cast { lay: [dir[0] * len, dir[1] * len], strength: 0.85 * weight(score), score })
        }
    }
}

/// For each caster, the lights it throws a shadow in (the few that light
/// it most): the light's and the caster's places in `l`, and the shadow.
pub(crate) fn casts(l: &Lighting) -> Vec<(usize, usize, Cast)> {
    let mut out = Vec::new();
    let mut found: Vec<(usize, Cast)> = Vec::new();
    for (ci, c) in l.casters.iter().enumerate() {
        if c.tex == 0 || c.size[0] <= 0.0 || c.size[1] <= 0.0 {
            continue;
        }
        found.clear();
        found.extend(l.lights.iter().enumerate().filter_map(|(i, light)| Some((i, cast_of(light, c)?))));
        found.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
        out.extend(found.iter().take(CAST_LIGHTS).map(|(i, cast)| (*i, ci, *cast)));
    }
    out
}

/// Packs the walls and then their faces (both moved by the offset) that
/// are within `margin` of the screen into `out`. Returns the number of each.
pub(crate) fn pack_occluders(l: &Lighting, screen: (f32, f32), margin: f32, out: &mut Vec<f32>) -> (u32, u32) {
    out.clear();
    let mut push = |list: &[[f32; 4]]| {
        let mut n = 0;
        for o in list {
            let (x, y, w, h) = (o[0] + l.offset[0], o[1] + l.offset[1], o[2], o[3]);
            if w <= 0.0 || h <= 0.0 || x + w < -margin || y + h < -margin || x > screen.0 + margin || y > screen.1 + margin {
                continue;
            }
            out.extend_from_slice(&[x, y, w, h]);
            n += 1;
        }
        n
    };
    let walls = push(&l.occluders);
    let faces = if walls > 0 { push(&l.faces) } else { 0 };
    (walls, faces)
}

impl LightPass {
    /// `pane_layout`: the layout of the bind group (a texture and its
    /// sampler) that `encode` is given for each pane or caster texture.
    pub(crate) fn new(device: &wgpu::Device, pane_layout: &wgpu::BindGroupLayout) -> LightPass {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lighting globals"),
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
        // Five textures (distance field, light map, air map, scene, and one
        // more) and a sampler; each pass reads some of them.
        let mut entries: Vec<wgpu::BindGroupLayoutEntry> = (0..5)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                // The light pass reads the distance field per light, too.
                visibility: if binding == 0 { wgpu::ShaderStages::VERTEX_FRAGMENT } else { wgpu::ShaderStages::FRAGMENT },
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            })
            .collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 5,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lighting textures"),
            entries: &entries,
        });
        let uniform = || {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lighting globals"),
                size: (GLOBALS * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lighting globals"),
                layout: &uniform_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            });
            (buffer, bind)
        };
        let (globals, globals_bind) = uniform();
        let (wide_globals, wide_bind) = uniform();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("lighting.wgsl"));
        let layout = |groups: &[&wgpu::BindGroupLayout]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("lighting"),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        let sdf_layout = layout(&[&uniform_layout]);
        let tex_pipe_layout = layout(&[&uniform_layout, &tex_layout]);
        let pane_pipe_layout = layout(&[&uniform_layout, &tex_layout, pane_layout]);

        use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as Op, ColorWrites};
        let min = BlendComponent { src_factor: F::One, dst_factor: F::One, operation: Op::Min };
        let add = BlendComponent { src_factor: F::One, dst_factor: F::One, operation: Op::Add };
        let min = Some(wgpu::BlendState { color: min, alpha: min });
        let add = Some(wgpu::BlendState { color: add, alpha: add });
        const OCC_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x4];
        const LIGHT_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4
        ];
        let pipeline = |layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: &str,
                        buffers: &[wgpu::VertexBufferLayout],
                        targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("lighting"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: vs,
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: fs,
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let to = |format, blend, write_mask| Some(wgpu::ColorTargetState { format, blend, write_mask });
        let instanced = |stride: usize, attrs: &'static [wgpu::VertexAttribute]| wgpu::VertexBufferLayout {
            array_stride: (stride * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: attrs,
        };
        let sdf_pipe = pipeline(
            &sdf_layout,
            "sdf_vs",
            "sdf_fs",
            &[instanced(OCCLUDER_FLOATS, &OCC_ATTRS)],
            &[to(FIELD_FORMAT, min, ColorWrites::ALL)],
        );
        let light_pipe = pipeline(
            &tex_pipe_layout,
            "light_vs",
            "light_fs",
            &[instanced(LIGHT_FLOATS, &LIGHT_ATTRS)],
            &[to(HDR_FORMAT, add, ColorWrites::ALL), to(HDR_FORMAT, add, ColorWrites::ALL)],
        );
        let pane_pipe = pipeline(
            &pane_pipe_layout,
            "pane_vs",
            "pane_fs",
            &[instanced(LIGHT_FLOATS, &LIGHT_ATTRS)],
            &[to(HDR_FORMAT, add, ColorWrites::ALL), to(HDR_FORMAT, add, ColorWrites::ALL)],
        );
        // The lights alone, for the low-resolution copy the bounce reads.
        let wide_pipe = pipeline(
            &tex_pipe_layout,
            "light_vs",
            "wide_fs",
            &[instanced(LIGHT_FLOATS, &LIGHT_ATTRS)],
            &[to(HDR_FORMAT, add, ColorWrites::ALL)],
        );
        const CAST_ATTRS: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
            6 => Float32x4, 7 => Float32x4, 8 => Float32x4
        ];
        let cast_pipe = pipeline(
            &pane_pipe_layout,
            "cast_vs",
            "cast_fs",
            &[instanced(CAST_FLOATS, &CAST_ATTRS)],
            &[to(HDR_FORMAT, add, ColorWrites::ALL), to(HDR_FORMAT, add, ColorWrites::ALL)],
        );
        let full = |fs: &str, format, blend, write_mask| {
            pipeline(&tex_pipe_layout, "full_vs", fs, &[], &[to(format, blend, write_mask)])
        };
        let capacity = 1 << 14;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lighting instances"),
            size: capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        LightPass {
            empty: target(device, HDR_FORMAT, 1, 1),
            globals,
            globals_bind,
            wide_globals,
            wide_bind,
            wide_pipe,
            sdf_pipe,
            light_pipe,
            pane_pipe,
            cast_pipe,
            bounce_src_pipe: pipeline(
                &tex_pipe_layout,
                "full_vs",
                "bounce_src_fs",
                &[],
                &[to(HDR_FORMAT, None, ColorWrites::ALL), to(HDR_FORMAT, None, ColorWrites::ALL)],
            ),
            bounce_blur_pipe: full("bounce_blur_fs", HDR_FORMAT, None, ColorWrites::ALL),
            // The light map's alpha holds something else; leave it alone.
            bounce_add_pipe: full("bounce_add_fs", HDR_FORMAT, add, ColorWrites::COLOR),
            bloom_pre_pipe: full("bloom_pre_fs", HDR_FORMAT, None, ColorWrites::ALL),
            bloom_down_pipe: full("bloom_down_fs", HDR_FORMAT, None, ColorWrites::ALL),
            bloom_up_pipe: full("bloom_up_fs", HDR_FORMAT, add, ColorWrites::ALL),
            apply_pipe: full("apply_fs", SCENE_FORMAT, None, ColorWrites::ALL),
            tex_layout,
            sampler,
            set: None,
            margin: 0,
            instances,
            capacity,
            data: Vec::new(),
            lit: Vec::new(),
            panes: Vec::new(),
            cast_buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lighting casts"),
                size: 1 << 12,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            cast_capacity: 1 << 12,
            cast_data: Vec::new(),
            cast_tex: Vec::new(),
        }
    }

    /// A bind group of the distance field, light map, air map, scene copy
    /// and one more texture, in that order; `None` binds a blank.
    fn bind(&self, device: &wgpu::Device, textures: [Option<&Target>; 5]) -> wgpu::BindGroup {
        let view = |i: usize| wgpu::BindingResource::TextureView(&textures[i].unwrap_or(&self.empty).view);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lighting"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: view(0) },
                wgpu::BindGroupEntry { binding: 1, resource: view(1) },
                wgpu::BindGroupEntry { binding: 2, resource: view(2) },
                wgpu::BindGroupEntry { binding: 3, resource: view(3) },
                wgpu::BindGroupEntry { binding: 4, resource: view(4) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        })
    }

    fn build(&self, device: &wgpu::Device, key: Key) -> Set {
        let (lw, lh) = key.logical;
        let k = key.map_scale;
        let field = target(device, FIELD_FORMAT, lw + 2 * key.margin, lh + 2 * key.margin);
        let map = target(device, HDR_FORMAT, lw * k, lh * k);
        let air = target(device, HDR_FORMAT, lw * k, lh * k);
        let copy = target(device, SCENE_FORMAT, key.out.0, key.out.1);
        let bounce = key.bounce.then(|| {
            let (w, h) = ((lw + 2 * WIDE).div_ceil(BOUNCE_CELL), (lh + 2 * WIDE).div_ceil(BOUNCE_CELL));
            [(); 5].map(|_| target(device, HDR_FORMAT, w, h))
        });
        let mut bloom = Vec::new();
        if key.bloom {
            let (mut w, mut h) = (lw, lh);
            for _ in 0..BLOOM_LEVELS {
                bloom.push(target(device, HDR_FORMAT, w, h));
                (w, h) = (w.div_ceil(2), h.div_ceil(2));
            }
        }
        let f = Some(&field);
        let lit = [f, Some(&map), Some(&air), Some(&copy)];
        Set {
            light_bind: self.bind(device, [f, None, None, None, None]),
            apply_bind: self.bind(device, [lit[0], lit[1], lit[2], lit[3], bloom.get(1)]),
            bounce_src_bind: self.bind(device, [f, Some(&map), None, Some(&copy), bounce.as_ref().map(|b| &b[4])]),
            bounce_binds: bounce.iter().flatten().map(|t| self.bind(device, [f, None, None, None, Some(t)])).collect(),
            bounce_add_bind: self.bind(device, [f, bounce.as_ref().map(|b| &b[2]), None, None, bounce.as_ref().map(|b| &b[1])]),
            bloom_pre_bind: self.bind(device, [lit[0], lit[1], lit[2], lit[3], None]),
            bloom_binds: bloom.iter().map(|t| self.bind(device, [None, None, None, None, Some(t)])).collect(),
            key,
            field,
            map,
            air,
            copy,
            bounce,
            bloom,
        }
    }

    /// Records the lighting of `l` onto `scene` (`out` pixels covering
    /// `logical` pixels) into `encoder`. `texture` gives the bind group
    /// and the logical size of a texture that shapes a window pane or is a
    /// caster's picture, if the texture exists.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode<'a>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::Texture,
        out: (u32, u32),
        logical: (f32, f32),
        l: &Lighting,
        texture: &dyn Fn(TexId) -> Option<(&'a wgpu::BindGroup, [f32; 2])>,
    ) {
        let (pw, ph) = out;
        let (lw, lh) = logical;
        let (sx, sy) = (pw as f32 / lw, ph as f32 / lh);
        // The lit area in output pixels; nothing to do if it is empty.
        let x0 = (l.clip[0] * sx).round().clamp(0.0, pw as f32);
        let y0 = (l.clip[1] * sy).round().clamp(0.0, ph as f32);
        let x1 = ((l.clip[0] + l.clip[2]) * sx).round().clamp(0.0, pw as f32);
        let y1 = ((l.clip[1] + l.clip[3]) * sy).round().clamp(0.0, ph as f32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }

        // Occluders go first in the buffer (walls, then faces), then lights.
        let mut data = std::mem::take(&mut self.data);
        let mut lit = std::mem::take(&mut self.lit);
        let mut panes = std::mem::take(&mut self.panes);
        // With bounce, lights that only reach the margin count too.
        let wide = if l.bounce > 0.0 { WIDE as f32 } else { 0.0 };
        let area = [l.clip[0] - wide, l.clip[1] - wide, l.clip[2] + 2.0 * wide, l.clip[3] + 2.0 * wide];
        let (lights, reach) = pack_lights(l, area, &|t| texture(t).is_some(), &mut lit, &mut panes);
        let bounce = l.bounce > 0.0 && lights > 0;
        let bloom = l.bloom > 0.0 && (lights > 0 || l.ambient.iter().any(|a| *a > 1.0));
        let contact = if lights > 0 { l.contact.max(0.0) } else { 0.0 };
        if reach > 0.0 {
            self.margin = self.margin.max(((reach / 32.0).ceil() as u32 * 32).min(MAX_MARGIN));
        }
        if bounce {
            self.margin = self.margin.max(WIDE);
        }
        let (walls, faces) = if reach > 0.0 || bounce || contact > 0.0 {
            pack_occluders(l, logical, self.margin as f32 + SDF_RANGE, &mut data)
        } else {
            data.clear();
            (0, 0)
        };
        let occluders = walls + faces;
        // The shadows of casters: the light's numbers, then the caster's.
        self.cast_data.clear();
        self.cast_tex.clear();
        for (li, ci, cast) in casts(l) {
            let (light, c) = (&l.lights[li], &l.casters[ci]);
            let (Some(floats), Some((_, size))) = (light_floats(light, area, false), texture(c.tex)) else { continue };
            if size[0] <= 0.0 || size[1] <= 0.0 {
                continue;
            }
            self.cast_data.extend_from_slice(&floats);
            self.cast_data.extend_from_slice(&[c.feet[0], c.feet[1], c.size[0], c.size[1]]);
            self.cast_data.extend_from_slice(&[cast.lay[0], cast.lay[1], cast.strength, 0.0]);
            self.cast_data.extend_from_slice(&[c.src[0] / size[0], c.src[1] / size[1], c.src[2] / size[0], c.src[3] / size[1]]);
            self.cast_tex.push(c.tex);
        }
        let cast_bytes: &[u8] = bytemuck::cast_slice(&self.cast_data);
        if cast_bytes.len() as u64 > self.cast_capacity {
            self.cast_capacity = (cast_bytes.len() as u64).next_power_of_two();
            self.cast_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lighting casts"),
                size: self.cast_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !cast_bytes.is_empty() {
            queue.write_buffer(&self.cast_buffer, 0, cast_bytes);
        }
        let split = (occluders as usize * OCCLUDER_FLOATS * 4) as u64;
        data.extend_from_slice(&lit);
        let bytes: &[u8] = bytemuck::cast_slice(&data);
        if bytes.len() as u64 > self.capacity {
            self.capacity = (bytes.len() as u64).next_power_of_two();
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lighting instances"),
                size: self.capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.instances, 0, bytes);
        }
        let end = bytes.len() as u64;
        self.data = data;
        self.lit = lit;
        self.panes = panes;

        // What the suns give in the open, which the shader leaves out of
        // the haze around lights.
        let mut sun = [0.0f32; 3];
        for s in l.lights.iter().filter(|s| s.kind == LightKind::Sun && s.intensity > 0.0) {
            for (total, c) in sun.iter_mut().zip(s.color) {
                *total += c * s.intensity;
            }
        }
        let (lwi, lhi) = (lw.ceil() as u32, lh.ceil() as u32);
        // Targets are rebuilt when the size changes or an effect is first
        // used; an effect that is switched off keeps its targets.
        let had = self.set.as_ref().map(|s| s.key);
        let mut key = Key {
            out,
            logical: (lwi, lhi),
            map_scale: map_scale(sx.min(sy)),
            margin: self.margin,
            bounce,
            bloom,
        };
        if let Some(had) = had.filter(|h| (h.out, h.logical, h.map_scale) == (key.out, key.logical, key.map_scale)) {
            key.bounce |= had.bounce;
            key.bloom |= had.bloom;
        }
        if had != Some(key) {
            self.set = Some(self.build(device, key));
        }
        let set = self.set.as_ref().unwrap();

        // The map on screen; without a size, everywhere.
        let bounds = match l.map_size {
            [w, h] if w > 0.0 && h > 0.0 => [l.offset[0], l.offset[1], l.offset[0] + w, l.offset[1] + h],
            _ => [-1e9, -1e9, 1e9, 1e9],
        };
        let mut globals: [f32; GLOBALS] = [
            lw, lh, l.shadow_length.max(0.0), SDF_RANGE,
            l.ambient[0], l.ambient[1], l.ambient[2], l.glow.max(0.0),
            pw as f32, ph as f32, 0.0, l.time,
            key.margin as f32, (occluders > 0) as u32 as f32, walls as f32, faces as f32,
            if bounce { l.bounce } else { 0.0 }, if bloom { l.bloom } else { 0.0 }, l.relief.max(0.0), contact,
            l.exposure.max(0.0), l.saturation.max(0.0), l.contrast.max(0.0), 0.0,
            l.clip[0], l.clip[1], l.clip[0] + l.clip[2], l.clip[1] + l.clip[3],
            sun[0], sun[1], sun[2], 0.0,
            0.0, WIDE as f32, 0.0, 0.0,
            bounds[0], bounds[1], bounds[2], bounds[3],
            l.ambience.clouds, l.ambience.motes.code(), l.ambience.wind, 0.0,
            l.offset[0], l.offset[1], 0.0, 0.0,
            l.fog.color[0], l.fog.color[1], l.fog.color[2], l.fog.density,
            l.fog.scale, l.fog.speed, l.fog.height, l.fog.glow,
        ];
        queue.write_buffer(&self.globals, 0, bytemuck::cast_slice(&globals));
        globals[32] = WIDE as f32;
        queue.write_buffer(&self.wide_globals, 0, bytemuck::cast_slice(&globals));

        encoder.copy_texture_to_texture(
            scene.as_image_copy(),
            set.copy.texture.as_image_copy(),
            wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 },
        );
        if occluders > 0 {
            let far = wgpu::Color { r: SDF_RANGE as f64, g: SDF_RANGE as f64, b: 0.0, a: 1.0 };
            let mut pass = begin(encoder, &[&set.field.view], Some(far));
            pass.set_pipeline(&self.sdf_pipe);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..split));
            pass.draw(0..6, 0..occluders);
        }
        {
            let mut pass = begin(encoder, &[&set.map.view, &set.air.view], Some(wgpu::Color::TRANSPARENT));
            if lights > 0 {
                pass.set_pipeline(&self.light_pipe);
                pass.set_bind_group(0, &self.globals_bind, &[]);
                pass.set_bind_group(1, &set.light_bind, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(split..end));
                pass.draw(0..6, 0..lights);
                // The glass of each window with a mask.
                for (n, tex) in &self.panes {
                    let Some((bind, _)) = texture(*tex) else { continue };
                    pass.set_pipeline(&self.pane_pipe);
                    pass.set_bind_group(2, bind, &[]);
                    pass.draw(0..6, *n..*n + 1);
                }
                // Each caster's shadow takes its light away again.
                if !self.cast_tex.is_empty() {
                    pass.set_pipeline(&self.cast_pipe);
                    pass.set_vertex_buffer(0, self.cast_buffer.slice(..));
                    for (n, tex) in self.cast_tex.iter().enumerate() {
                        let Some((bind, _)) = texture(*tex) else { continue };
                        pass.set_bind_group(2, bind, &[]);
                        pass.draw(0..6, n as u32..n as u32 + 1);
                    }
                }
            }
        }
        // A pass over the whole of `to`; `n` reaches the shader as a number.
        let full = |encoder: &mut wgpu::CommandEncoder,
                    to: &Target,
                    clear: bool,
                    pipe: &wgpu::RenderPipeline,
                    bind: &wgpu::BindGroup,
                    n: u32,
                    scissor: Option<[u32; 4]>| {
            let mut pass = begin(encoder, &[&to.view], clear.then_some(wgpu::Color::TRANSPARENT));
            if let Some([x, y, w, h]) = scissor {
                if w == 0 || h == 0 {
                    return;
                }
                pass.set_scissor_rect(x, y, w, h);
            }
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(1, bind, &[]);
            pass.draw(0..3, n..n + 1);
        };
        if let (true, Some(b)) = (bounce, &set.bounce) {
            {
                // The lights once more, over the screen and its margin.
                let mut pass = begin(encoder, &[&b[4].view], Some(wgpu::Color::TRANSPARENT));
                pass.set_pipeline(&self.wide_pipe);
                pass.set_bind_group(0, &self.wide_bind, &[]);
                pass.set_bind_group(1, &set.light_bind, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(split..end));
                pass.draw(0..6, 0..lights);
            }
            {
                let mut pass = begin(encoder, &[&b[0].view, &b[3].view], Some(wgpu::Color::TRANSPARENT));
                pass.set_pipeline(&self.bounce_src_pipe);
                pass.set_bind_group(0, &self.globals_bind, &[]);
                pass.set_bind_group(1, &set.bounce_src_bind, &[]);
                pass.draw(0..3, 0..1);
            }
            // Seven steps from target 0 end in target 1; five from target 3
            // end in target 2.
            let mut at = 0;
            for step in BOUNCE_STEPS {
                full(encoder, &b[1 - at], true, &self.bounce_blur_pipe, &set.bounce_binds[at], step, None);
                at = 1 - at;
            }
            let mut at = 3;
            for step in TOP_STEPS {
                full(encoder, &b[5 - at], true, &self.bounce_blur_pipe, &set.bounce_binds[at], step, None);
                at = 5 - at;
            }
            full(encoder, &set.map, false, &self.bounce_add_pipe, &set.bounce_add_bind, 0, None);
        }
        if bloom && set.bloom.len() == BLOOM_LEVELS {
            // Only the lit area can bloom.
            let fit = |v: f32, max: u32| (v.max(0.0) as u32).min(max);
            let top = &set.bloom[0];
            let (cx0, cy0) = (fit(l.clip[0].floor(), top.w), fit(l.clip[1].floor(), top.h));
            let (cx1, cy1) = (fit((l.clip[0] + l.clip[2]).ceil(), top.w), fit((l.clip[1] + l.clip[3]).ceil(), top.h));
            let area = [cx0, cy0, cx1.saturating_sub(cx0), cy1.saturating_sub(cy0)];
            full(encoder, top, true, &self.bloom_pre_pipe, &set.bloom_pre_bind, 0, Some(area));
            for i in 1..BLOOM_LEVELS {
                full(encoder, &set.bloom[i], true, &self.bloom_down_pipe, &set.bloom_binds[i - 1], 0, None);
            }
            for i in (1..BLOOM_LEVELS - 1).rev() {
                full(encoder, &set.bloom[i], false, &self.bloom_up_pipe, &set.bloom_binds[i + 1], 0, None);
            }
        }
        let view = scene.create_view(&Default::default());
        let mut pass = begin(encoder, &[&view], None);
        pass.set_scissor_rect(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
        pass.set_pipeline(&self.apply_pipe);
        pass.set_bind_group(0, &self.globals_bind, &[]);
        pass.set_bind_group(1, &set.apply_bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    views: &[&'a wgpu::TextureView],
    clear: Option<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    let attachments: Vec<_> = views
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: match clear {
                        Some(c) => wgpu::LoadOp::Clear(c),
                        None => wgpu::LoadOp::Load,
                    },
                    store: wgpu::StoreOp::Store,
                },
            })
        })
        .collect();
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("lighting"),
        color_attachments: &attachments,
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Light;

    #[test]
    fn shadows_are_short_near_a_light_and_longer_further_off() {
        let c = |x: f32| Caster { id: 1, tex: 1, src: [0.0; 4], feet: [x, 100.0], size: [32.0, 32.0] };
        let torch = Light { pos: [0.0, 100.0], radius: 300.0, shadows: true, height: 32.0, ..Default::default() };
        let len = |x: f32| cast_of(&torch, &c(x)).map(|k| k.lay[0]);
        let (near, mid, far) = (len(30.0).unwrap(), len(60.0).unwrap(), len(200.0).unwrap());
        assert!(near < mid && mid < far, "{near} {mid} {far}");
        assert!((near - 15.0).abs() < 0.01 && (far - 40.0).abs() < 0.01, "from half as long as the caster is tall to a quarter longer");
        assert_eq!(cast_of(&torch, &c(60.0)).unwrap().lay[1], 0.0, "straight away from the light");
        // A large picture throws no longer a shadow than a tall person does.
        let giant = Caster { size: [120.0, 120.0], ..c(200.0) };
        assert_eq!(cast_of(&torch, &giant).unwrap().lay[0], CAST_TALL * 1.25);
        // A higher light throws a shorter shadow.
        assert!(cast_of(&Light { height: 96.0, ..torch }, &c(60.0)).unwrap().lay[0] < mid);
        // None beyond the light's reach, from a light that casts no
        // shadows, or from one the caster carries.
        assert_eq!(len(290.0), None);
        assert_eq!(cast_of(&Light { shadows: false, ..torch }, &c(60.0)), None);
        assert_eq!(cast_of(&Light { pos: [60.0, 88.0], ..torch }, &c(60.0)), None);
        // The strongest lights are the ones a caster throws shadows in.
        let dimmer = |x: f32| Light { pos: [x, 100.0], intensity: 0.5, ..torch };
        let l = Lighting { lights: vec![dimmer(120.0), torch, dimmer(-20.0), Light { kind: LightKind::Sun, radius: 48.0, shadows: true, ..Default::default() }], casters: vec![c(60.0)], ..Default::default() };
        let lights: Vec<usize> = casts(&l).iter().map(|k| k.0).collect();
        assert_eq!(lights, vec![3, 1]);
        // The sun's shadow lies along its rays, as long as the caster is tall.
        assert_eq!(casts(&l)[0].2.lay, [32.0, 0.0]);
    }

    #[test]
    fn panes_are_numbered_among_the_lights_that_are_packed() {
        let window = |x: f32, pane: TexId| Light {
            pos: [x, 40.0],
            radius: 64.0,
            kind: LightKind::Shaft { half_width: 12.0, glass: 32.0, rise: 0.0, spread: 0.1 },
            pane,
            pane_width: 32.0,
            ..Default::default()
        };
        // The first window is far off screen, the third's texture is missing.
        let l = Lighting { lights: vec![window(-900.0, 5), window(50.0, 6), window(80.0, 7), window(110.0, 8)], ..Default::default() };
        let (mut out, mut panes) = (Vec::new(), Vec::new());
        let (n, _) = pack_lights(&l, [0.0, 0.0, 160.0, 120.0], &|t| t != 7, &mut out, &mut panes);
        assert_eq!(n, 3);
        assert_eq!(panes, vec![(0, 6), (2, 8)]);
        // Only a light with a pane texture is told to leave its rectangle out.
        let masked: Vec<f32> = out.chunks(LIGHT_FLOATS).map(|c| c[23]).collect();
        assert_eq!(masked, vec![1.0, 0.0, 1.0]);
    }
}
