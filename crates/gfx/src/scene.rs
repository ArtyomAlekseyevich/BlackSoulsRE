//! The display list: everything needed to draw one logic tick, in logical
//! pixels, already sorted back to front.

use rgx_tilemap::{BuildOptions, FxKind, Layers, MapData, TileFx, SHADOW};
use std::collections::HashMap;
use std::sync::Arc;

/// Identifies a bitmap's texture. 0 means no texture (a solid colour).
pub type TexId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Normal,
    Add,
    Sub,
}

#[derive(Clone, Debug)]
pub struct Quad {
    /// Stable identity across ticks, used to interpolate motion. 0 = none.
    pub key: u64,
    pub tex: TexId,
    /// Source x, y, w, h in logical texels (stored pixels / the texture's scale).
    pub src: [f32; 4],
    /// Screen position of the origin point.
    pub pos: [f32; 2],
    /// Origin inside the unscaled rectangle.
    pub origin: [f32; 2],
    /// Unscaled size on screen.
    pub size: [f32; 2],
    pub scale: [f32; 2],
    /// Degrees, counter-clockwise.
    pub angle: f32,
    pub opacity: f32,
    pub blend: Blend,
    /// Colour to mix towards; alpha is the amount.
    pub color: [f32; 4],
    /// Red, green, blue shifts in -1..1 and grey amount in 0..1.
    pub tone: [f32; 4],
    /// Scissor rectangle x, y, w, h.
    pub clip: [f32; 4],
    /// Repeat `src` across the quad, starting this many texels in.
    pub wrap: Option<[f32; 2]>,
    pub mirror: bool,
    /// Rows from the bottom of `src` drawn at reduced opacity, and that opacity.
    pub bush: [f32; 2],
    /// Life added in the shader: swaying, glinting, blending.
    pub fx: QuadFx,
}

/// What the shader does to a quad besides drawing it. Positions are map
/// pixels, so effects stay put as the view scrolls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuadFx {
    pub mode: FxMode,
    /// Map pixel of the quad's top-left corner.
    pub world: [f32; 2],
    /// Sway: how leafy the picture is, 0..1. Blend: 1 or -1, which side
    /// of the shared border's noise this cell takes the neighbour on.
    pub amount: f32,
    /// Sway: map y of the plant's foot (which stays still) and of its top
    /// (which moves the most). Blend: the neighbour's offset (dx, dy).
    pub aux: [f32; 2],
    /// Where the quad sits inside its 32 px cell (blend), in pixels.
    pub local: [f32; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FxMode {
    #[default]
    None,
    Sway,
    Water,
    /// A neighbouring floor spilling raggedly over the shared edge.
    Blend,
}

impl FxMode {
    pub fn code(self) -> f32 {
        match self {
            FxMode::None => 0.0,
            FxMode::Sway => 1.0,
            FxMode::Water => 2.0,
            FxMode::Blend => 3.0,
        }
    }
}

impl Quad {
    /// An unrotated image at `dst` (x, y, w, h).
    pub fn image(tex: TexId, src: [f32; 4], dst: [f32; 4], clip: [f32; 4]) -> Quad {
        Quad {
            key: 0,
            tex,
            src,
            pos: [dst[0], dst[1]],
            origin: [0.0, 0.0],
            size: [dst[2], dst[3]],
            scale: [1.0, 1.0],
            angle: 0.0,
            opacity: 1.0,
            blend: Blend::Normal,
            color: [0.0; 4],
            tone: [0.0; 4],
            clip,
            wrap: None,
            mirror: false,
            bush: [0.0, 1.0],
            fx: QuadFx::default(),
        }
    }

    /// A filled rectangle. `color` is straight RGBA in 0..1.
    pub fn solid(dst: [f32; 4], color: [f32; 4], clip: [f32; 4]) -> Quad {
        let mut q = Quad::image(0, [0.0, 0.0, 1.0, 1.0], dst, clip);
        q.color = [color[0], color[1], color[2], 1.0];
        q.opacity = color[3];
        q
    }
}

/// A snapshot of a script-side table of 16-bit integers.
#[derive(Debug)]
pub struct Table {
    pub xsize: usize,
    pub ysize: usize,
    pub zsize: usize,
    pub data: Vec<i16>,
}

/// One of a tilemap's two passes: below characters or above them.
#[derive(Clone, Debug)]
pub struct TilemapCmd {
    pub key: u64,
    pub above: bool,
    pub map: Arc<Table>,
    pub flags: Arc<Table>,
    pub tex: [TexId; 9],
    pub ox: f32,
    pub oy: f32,
    /// Screen position of the view's top-left corner.
    pub offset: [f32; 2],
    pub view: [f32; 2],
    pub clip: [f32; 4],
    pub anim: u32,
    pub tone: [f32; 4],
}

/// What shape a light has.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LightKind {
    /// Shines from `pos` in every direction, or within `cone`.
    #[default]
    Point,
    /// Light through an opening (a window): parallel rays entering along a
    /// sill centred on `pos` and travelling in direction `cone[0]` for
    /// `radius` pixels across the floor, fading along the way.
    Shaft {
        /// Half the opening's width in pixels.
        half_width: f32,
        /// Height in pixels of the pane, which is lit fully so the glass
        /// itself glows. It is as wide as the opening (or shaped by the
        /// light's `pane`) and sits `rise` pixels above `pos` (up the
        /// screen). The wall between the pane and `pos` gets no direct
        /// light, and the beam lands further from `pos` the higher `rise` is.
        glass: f32,
        rise: f32,
        /// How much the beam widens (and its edge softens) per pixel travelled.
        spread: f32,
    },
    /// The sun or moon: parallel rays over the whole lit area travelling in
    /// direction `cone[0]`. `radius` is how many pixels long the shadow of an
    /// occluder is; `pos` is unused.
    Sun,
}

/// One dynamic light, in logical screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Stable identity across ticks, used to interpolate. 0 = none.
    pub id: u64,
    pub pos: [f32; 2],
    /// Distance at which the light has faded to nothing.
    pub radius: f32,
    /// Straight RGB in 0..1.
    pub color: [f32; 3],
    /// Brightness multiplier; 1 lights a surface fully at the centre.
    pub intensity: f32,
    /// Shape of the falloff: 1 is the default smooth curve, higher is
    /// tighter around the centre, lower is flatter.
    pub falloff: f32,
    /// Spotlight: direction in radians (0 = right, y down), half the spread in
    /// radians, and the softness of its edges in radians. A half spread of 0
    /// or at least pi is a point light.
    pub cone: [f32; 3],
    /// Masked by the frame's occluders.
    pub shadows: bool,
    /// Radius of the light source itself, which sets how soft shadow edges
    /// are (larger is softer).
    pub size: f32,
    pub kind: LightKind,
    /// Height of the source above the floor in pixels, for relief shading
    /// (low lights rake across surfaces, high ones light them flatly).
    pub height: f32,
    /// A shaft's pane shaped by a texture instead of being a rectangle:
    /// the texture is stretched over the pane, `pane_width` pixels wide and
    /// centred on `pos`, and its alpha says how much each pixel glows.
    /// 0 = no texture.
    pub pane: TexId,
    pub pane_width: f32,
}

impl Default for Light {
    fn default() -> Light {
        Light {
            id: 0,
            pos: [0.0, 0.0],
            radius: 96.0,
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            falloff: 1.0,
            cone: [0.0; 3],
            shadows: false,
            size: 6.0,
            kind: LightKind::Point,
            height: 32.0,
            pane: 0,
            pane_width: 0.0,
        }
    }
}

/// A character that casts a shadow: a soft contact shadow under its feet,
/// nudged away from each light that lights it strongly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caster {
    /// Stable identity across ticks, used to interpolate. 0 = none.
    pub id: u64,
    pub tex: TexId,
    /// The picture in its texture: x, y, w, h in logical texels.
    pub src: [f32; 4],
    /// Screen position of the bottom centre of the picture.
    pub feet: [f32; 2],
    /// Size of the picture on screen.
    pub size: [f32; 2],
}

/// Multiplies everything drawn before it by a light map. Commands after it
/// (pictures, windows, messages) are not lit.
#[derive(Clone, Debug, PartialEq)]
pub struct Lighting {
    /// Light everywhere, as a multiplier per channel (1 = unchanged).
    pub ambient: [f32; 3],
    /// Strength of the additive glow around lights.
    pub glow: f32,
    /// How far shadows reach, as a fraction of the distance from the light to
    /// the shaded point (wall height over light height). 1 or more gives
    /// full line-of-sight shadows.
    pub shadow_length: f32,
    /// Area that is lit, x, y, w, h.
    pub clip: [f32; 4],
    /// Screen position of the occluders' origin, so they move with the map.
    pub offset: [f32; 2],
    /// Size of the map, whose top-left corner is at `offset`: nothing
    /// beyond it gives off light. Zero when the map has no edges.
    pub map_size: [f32; 2],
    /// Rectangles x, y, w, h relative to `offset` that cast shadows: walls
    /// seen from above.
    pub occluders: Arc<Vec<[f32; 4]>>,
    /// The parts of the occluders that are wall faces (the front that
    /// comes down to the floor, lit like the floor at its foot); the rest
    /// are wall tops. Empty when that is not known: the lowest tile of
    /// every occluder is then taken to be its face.
    pub faces: Arc<Vec<[f32; 4]>>,
    pub lights: Vec<Light>,
    /// The characters that cast shadows from lights that do.
    pub casters: Vec<Caster>,
    /// Strength of indirect light: light bouncing off lit surfaces into
    /// their surroundings. 0 = direct light only.
    pub bounce: f32,
    /// Strength of the bloom around very bright pixels. 0 = none.
    pub bloom: f32,
    /// How strongly surfaces show relief (derived from the art) under
    /// raking light. 0 = flat.
    pub relief: f32,
    /// Strength of contact shadows where floors meet occluders. 0 = none.
    pub contact: f32,
    /// Overall brightness multiplier applied to the light (not the art).
    pub exposure: f32,
    /// Colour grade of the lit result: 1 leaves it unchanged.
    pub saturation: f32,
    pub contrast: f32,
    /// Frame counter, for motion in the air (dust in light shafts).
    pub time: f32,
    /// Wind, ground blending, clouds, motes, water glints.
    pub ambience: Ambience,
    /// Fog in the air, lit by the lights.
    pub fog: Fog,
}

/// Layered fog lit by the map's lights. Off while `density` is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fog {
    /// 0..1.
    pub density: f32,
    /// Its colour in full light, 0..1.
    pub color: [f32; 3],
    /// Size of the billows; 1 is the default.
    pub scale: f32,
    /// Drift speed; 1 is the default.
    pub speed: f32,
    /// How high the top layer is, in logical pixels.
    pub height: f32,
    /// How much light it catches from the lights.
    pub glow: f32,
}

/// Life on the map. All off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ambience {
    /// 0..1: how strongly leafy tiles sway.
    pub wind: f32,
    /// Soft, ragged borders between floor materials.
    pub blend_ground: bool,
    /// 0..1: shadows of drifting clouds on sunlit ground.
    pub clouds: f32,
    pub motes: MoteKind,
    /// Glints on water tiles.
    pub water: bool,
    /// 0..1: leaves falling from tree crowns.
    pub leaves: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MoteKind {
    #[default]
    None,
    /// Specks of pollen and dust catching the sun.
    Pollen,
    /// Slow, softly glowing fireflies.
    Fireflies,
}

impl MoteKind {
    pub fn code(self) -> f32 {
        match self {
            MoteKind::None => 0.0,
            MoteKind::Pollen => 1.0,
            MoteKind::Fireflies => 2.0,
        }
    }
}

impl Default for Lighting {
    fn default() -> Lighting {
        Lighting {
            ambient: [1.0; 3],
            glow: 0.0,
            shadow_length: 0.5,
            clip: [0.0; 4],
            offset: [0.0; 2],
            map_size: [0.0; 2],
            occluders: Arc::new(Vec::new()),
            faces: Arc::new(Vec::new()),
            lights: Vec::new(),
            casters: Vec::new(),
            bounce: 0.0,
            bloom: 0.0,
            relief: 0.0,
            contact: 0.0,
            exposure: 1.0,
            saturation: 1.0,
            contrast: 1.0,
            time: 0.0,
            ambience: Ambience::default(),
            fog: Fog::default(),
        }
    }
}

/// How much of a light reaches distance `t` (as a fraction of its radius).
/// Smooth everywhere, 1 at the centre and exactly 0 from the radius on, so
/// there is no visible edge. Must match `attenuation` in `lighting.wgsl`.
pub fn attenuation(t: f32, falloff: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let window = (1.0 - t * t) * (1.0 - t * t);
    window.powf(falloff.max(0.05))
}

#[derive(Clone, Debug)]
pub enum Cmd {
    Quad(Quad),
    Tilemap(TilemapCmd),
    Lighting(Lighting),
}

pub struct Upload {
    pub id: TexId,
    /// Size in stored pixels.
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8.
    pub pixels: Arc<Vec<u8>>,
    /// Stored pixels per logical texel. Quads address the texture in logical
    /// texels (`width / scale` by `height / scale`); 0 is treated as 1.
    pub scale: u32,
}

/// Blend from the frozen image to the live scene.
#[derive(Clone, Copy, Debug)]
pub struct Mix {
    /// 0 shows the frozen image, 1 the live scene.
    pub t: f32,
    /// Greyscale wipe pattern, or 0 for a plain cross-fade.
    pub mask: TexId,
    /// Softness of the wipe edge, 0..1.
    pub vague: f32,
}

#[derive(Default)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub cmds: Vec<Cmd>,
    pub uploads: Vec<Upload>,
    pub frees: Vec<TexId>,
    pub brightness: f32,
    /// Logic ticks per second the game asked for.
    pub rate: u32,
    /// Keep this frame's image as the frozen image.
    pub capture_freeze: bool,
    pub mix: Option<Mix>,
}

/// A jump this large in one tick is a teleport, not motion.
const SNAP: f32 = 96.0;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t)]
}

fn far(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() > SNAP || (a[1] - b[1]).abs() > SNAP
}

/// Writes `curr` to `out` with positions blended from `prev` by `alpha`.
/// Only objects present in both ticks under the same key are blended.
pub fn interpolate(prev: &[Cmd], curr: &[Cmd], alpha: f32, out: &mut Vec<Cmd>) {
    out.clear();
    let mut quads: HashMap<u64, &Quad> = HashMap::new();
    let mut maps: HashMap<(u64, bool), &TilemapCmd> = HashMap::new();
    let mut lighting = None;
    for cmd in prev {
        match cmd {
            Cmd::Quad(q) if q.key != 0 => {
                quads.insert(q.key, q);
            }
            Cmd::Tilemap(t) => {
                maps.insert((t.key, t.above), t);
            }
            Cmd::Lighting(l) => {
                lighting.get_or_insert(l);
            }
            _ => {}
        }
    }
    for cmd in curr {
        out.push(match cmd {
            Cmd::Quad(q) => {
                let mut q = q.clone();
                if let Some(p) = quads.get(&q.key).filter(|p| !far(p.pos, q.pos)) {
                    q.pos = lerp2(p.pos, q.pos, alpha);
                    q.scale = lerp2(p.scale, q.scale, alpha);
                    q.size = lerp2(p.size, q.size, alpha);
                    q.opacity = lerp(p.opacity, q.opacity, alpha);
                    if (p.angle - q.angle).abs() < 90.0 {
                        q.angle = lerp(p.angle, q.angle, alpha);
                    }
                }
                Cmd::Quad(q)
            }
            Cmd::Tilemap(t) => {
                let mut t = t.clone();
                let prev = maps.get(&(t.key, t.above));
                if let Some(p) = prev.filter(|p| !far([p.ox, p.oy], [t.ox, t.oy])) {
                    t.ox = lerp(p.ox, t.ox, alpha);
                    t.oy = lerp(p.oy, t.oy, alpha);
                }
                Cmd::Tilemap(t)
            }
            Cmd::Lighting(l) => match lighting {
                Some(p) => Cmd::Lighting(blend_lighting(p, l, alpha)),
                None => Cmd::Lighting(l.clone()),
            },
        });
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

/// Blends angle `a` towards `b` the short way round.
fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let d = (b - a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    a + d * t
}

/// `curr` with its ambient, strengths, time, map offset and lights blended
/// from `prev`. Lights are matched by id; new ones, and ones that changed
/// kind, appear in place. Casters are matched by id too and move between
/// the ticks.
pub fn blend_lighting(prev: &Lighting, curr: &Lighting, alpha: f32) -> Lighting {
    let mut out = curr.clone();
    out.ambient = lerp3(prev.ambient, curr.ambient, alpha);
    out.glow = lerp(prev.glow, curr.glow, alpha);
    out.shadow_length = lerp(prev.shadow_length, curr.shadow_length, alpha);
    out.bounce = lerp(prev.bounce, curr.bounce, alpha);
    out.bloom = lerp(prev.bloom, curr.bloom, alpha);
    out.relief = lerp(prev.relief, curr.relief, alpha);
    out.contact = lerp(prev.contact, curr.contact, alpha);
    out.exposure = lerp(prev.exposure, curr.exposure, alpha);
    out.saturation = lerp(prev.saturation, curr.saturation, alpha);
    out.contrast = lerp(prev.contrast, curr.contrast, alpha);
    // A counter that was reset is not run backwards.
    if curr.time >= prev.time {
        out.time = lerp(prev.time, curr.time, alpha);
    }
    if !far(prev.offset, curr.offset) {
        out.offset = lerp2(prev.offset, curr.offset, alpha);
    }
    let feet: HashMap<u64, [f32; 2]> = prev.casters.iter().filter(|c| c.id != 0).map(|c| (c.id, c.feet)).collect();
    for c in &mut out.casters {
        if let Some(p) = feet.get(&c.id).filter(|p| !far(**p, c.feet)) {
            c.feet = lerp2(*p, c.feet, alpha);
        }
    }
    let before: HashMap<u64, &Light> = prev.lights.iter().filter(|l| l.id != 0).map(|l| (l.id, l)).collect();
    for l in &mut out.lights {
        let Some(p) = before.get(&l.id) else { continue };
        match (p.kind, &mut l.kind) {
            (LightKind::Point, LightKind::Point) => {
                if p.cone[1] > 0.0 && l.cone[1] > 0.0 {
                    l.cone[0] = lerp_angle(p.cone[0], l.cone[0], alpha);
                    l.cone[1] = lerp(p.cone[1], l.cone[1], alpha);
                    l.cone[2] = lerp(p.cone[2], l.cone[2], alpha);
                }
            }
            (LightKind::Shaft { half_width, glass, rise, spread }, LightKind::Shaft { half_width: w, glass: g, rise: r, spread: s }) => {
                *w = lerp(half_width, *w, alpha);
                *g = lerp(glass, *g, alpha);
                *r = lerp(rise, *r, alpha);
                *s = lerp(spread, *s, alpha);
                l.cone[0] = lerp_angle(p.cone[0], l.cone[0], alpha);
            }
            (LightKind::Sun, LightKind::Sun) => l.cone[0] = lerp_angle(p.cone[0], l.cone[0], alpha),
            _ => continue,
        }
        if !far(p.pos, l.pos) {
            l.pos = lerp2(p.pos, l.pos, alpha);
        }
        l.radius = lerp(p.radius, l.radius, alpha);
        l.intensity = lerp(p.intensity, l.intensity, alpha);
        l.color = lerp3(p.color, l.color, alpha);
        l.falloff = lerp(p.falloff, l.falloff, alpha);
        l.size = lerp(p.size, l.size, alpha);
        l.height = lerp(p.height, l.height, alpha);
        l.pane_width = lerp(p.pane_width, l.pane_width, alpha);
    }
    out
}

/// Reusable working memory for [`expand`].
#[derive(Default)]
pub struct Scratch {
    layers: Layers,
    built: Option<(u64, f32, f32, u32)>,
    /// Lighting commands met by the last [`expand`], each with the number of
    /// quads drawn before it.
    pub lighting: Vec<(usize, Lighting)>,
}

/// How leafy the picture at `src` on texture `tex` is, 0..1 (0 when not
/// known). The renderer works it out from the pixels of tileset sheets.
pub type Leafiness<'a> = &'a dyn Fn(TexId, [f32; 4]) -> f32;

/// Below this a tile does not sway.
const LEAFY: f32 = 0.2;

/// Flattens commands into quads, building tilemap geometry on the way.
/// Lighting commands are collected in `scratch.lighting`.
pub fn expand(cmds: &[Cmd], scratch: &mut Scratch, out: &mut Vec<Quad>) {
    expand_with(cmds, scratch, &|_, _| 0.0, out)
}

/// [`expand`], with the ambience of the frame's lighting applied to its
/// tilemaps: plants sway (as far as `leafy` says they are plants), water
/// glints, and floors blend into each other.
pub fn expand_with(cmds: &[Cmd], scratch: &mut Scratch, leafy: Leafiness, out: &mut Vec<Quad>) {
    out.clear();
    scratch.built = None;
    scratch.lighting.clear();
    let (amb, time) = cmds
        .iter()
        .find_map(|c| match c {
            Cmd::Lighting(l) => Some((l.ambience, l.time / 60.0)),
            _ => None,
        })
        .unwrap_or_default();
    for cmd in cmds {
        match cmd {
            Cmd::Quad(q) => out.push(q.clone()),
            Cmd::Lighting(l) => scratch.lighting.push((out.len(), l.clone())),
            Cmd::Tilemap(t) => {
                let map = MapData { xsize: t.map.xsize, ysize: t.map.ysize, zsize: t.map.zsize, data: &t.map.data };
                if map.zsize < 4 || map.data.len() < map.xsize * map.ysize * map.zsize {
                    continue;
                }
                // The two passes of one tilemap share geometry; build it once.
                let id = (t.key, t.ox, t.oy, t.anim);
                if scratch.built != Some(id) {
                    let opts = BuildOptions { blend_ground: amb.blend_ground };
                    rgx_tilemap::build_with(&map, &t.flags.data, t.ox, t.oy, t.view[0], t.view[1], t.anim, opts, &mut scratch.layers);
                    scratch.built = Some(id);
                }
                let (tiles, fxs) = if t.above {
                    (&scratch.layers.above, &scratch.layers.above_fx)
                } else {
                    (&scratch.layers.ground, &scratch.layers.ground_fx)
                };
                let sheet_tex = |sheet: u8| t.tex.get(sheet as usize).copied().unwrap_or(0);
                // Plants: how far up a column of leafy tiles reaches, memoised per cell.
                let mut stacks: HashMap<[u32; 2], (f32, f32)> = HashMap::new();
                for (tile, tfx) in tiles.iter().zip(fxs.iter().chain(std::iter::repeat(&TileFx::default()))) {
                    let dst = [tile.dst[0] + t.offset[0], tile.dst[1] + t.offset[1], tile.dst[2], tile.dst[3]];
                    let mut q = if tile.sheet == SHADOW {
                        Quad::solid(dst, [0.0, 0.0, 0.0, 0.5], t.clip)
                    } else {
                        let tex = sheet_tex(tile.sheet);
                        if tex == 0 {
                            continue;
                        }
                        Quad::image(tex, tile.src, dst, t.clip)
                    };
                    q.tone = t.tone;
                    q.fx.world = [tfx.world[0] + tfx.local[0], tfx.world[1] + tfx.local[1]];
                    q.fx.local = tfx.local;
                    match tfx.kind {
                        FxKind::Object if amb.wind > 0.0 && tile.sheet != SHADOW => {
                            let w = leafy(q.tex, tile.src);
                            if w >= LEAFY {
                                let (foot, top) = *stacks.entry(tfx.cell).or_insert_with(|| {
                                    plant_extent(&map, &t.flags.data, tfx, &|id| tile_leafiness(id, &sheet_tex, leafy))
                                });
                                q.fx.mode = FxMode::Sway;
                                q.fx.amount = w * amb.wind;
                                q.fx.aux = [foot, top];
                            }
                        }
                        FxKind::Water if amb.water => q.fx.mode = FxMode::Water,
                        FxKind::Blend(dx, dy, low) => {
                            q.fx.mode = FxMode::Blend;
                            q.fx.aux = [dx as f32, dy as f32];
                            q.fx.amount = if low { 1.0 } else { -1.0 };
                        }
                        _ => {}
                    }
                    out.push(q);
                }
                // Leaves falling from the crowns, over everything in the
                // map's above-characters pass.
                if t.above && amb.leaves > 0.0 {
                    let layers = &scratch.layers;
                    let all = layers.ground.iter().zip(layers.ground_fx.iter()).chain(layers.above.iter().zip(layers.above_fx.iter()));
                    for (tile, tfx) in all {
                        if tfx.kind != FxKind::Object || tile.sheet == SHADOW || tile.dst[2] < 32.0 {
                            continue;
                        }
                        let tex = sheet_tex(tile.sheet);
                        if tex == 0 || leafy(tex, tile.src) < CROWN {
                            continue;
                        }
                        let (foot, top) = *stacks.entry(tfx.cell).or_insert_with(|| {
                            plant_extent(&map, &t.flags.data, tfx, &|id| tile_leafiness(id, &sheet_tex, leafy))
                        });
                        // Trees only: two tiles high or more, and not from the lowest one.
                        if foot - top < 64.0 || tfx.world[1] + 32.0 >= foot {
                            continue;
                        }
                        let origin = [tile.dst[0] + t.offset[0], tile.dst[1] + t.offset[1]];
                        falling_leaves(tfx.cell, origin, time, amb, t.clip, t.tone, out);
                    }
                }
            }
        }
    }
}

/// Leafiness from which a tile counts as part of a tree's crown.
const CROWN: f32 = 0.45;

fn leaf_hash(a: u32, b: u32, c: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca77) ^ c.wrapping_mul(0xc2b2_ae3d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h & 0xff_ffff) as f32 / 0x100_0000 as f32
}

/// The leaves a crown tile at `cell` (drawn at `origin` on screen) is
/// dropping at `time` seconds: now and then one comes loose somewhere in
/// the tile, flutters down with the wind for a few seconds and fades.
/// Worked out from the time alone, so every frame agrees.
fn falling_leaves(cell: [u32; 2], origin: [f32; 2], time: f32, amb: Ambience, clip: [f32; 4], tone: [f32; 4], out: &mut Vec<Quad>) {
    const PERIOD: f32 = 9.0;
    const LIFE: f32 = 6.0;
    const COLORS: [[f32; 3]; 5] = [[0.62, 0.80, 0.28], [0.50, 0.70, 0.22], [0.82, 0.82, 0.34], [0.90, 0.66, 0.26], [0.76, 0.46, 0.18]];
    let id = cell[0].wrapping_mul(4099).wrapping_add(cell[1]);
    for stream in 0..2u32 {
        let phase = leaf_hash(id, stream, 7) * PERIOD;
        let t = time + phase;
        let cycle = (t / PERIOD).floor();
        let age = t - cycle * PERIOD;
        let c = cycle as i64 as u32;
        if age >= LIFE || leaf_hash(id, stream, c) >= 0.32 * amb.leaves {
            continue;
        }
        let h = |k: u32| leaf_hash(id ^ (k << 20), stream, c);
        let fall = 7.0 + h(1) * 6.0;
        let drift = (4.0 + 14.0 * amb.wind) * (0.6 + 0.8 * h(2));
        let sway = (age * (1.6 + h(3)) + h(4) * 6.28).sin() * (2.5 + 2.0 * h(5));
        let x = origin[0] + 3.0 + h(6) * 26.0 + drift * age + sway;
        let y = origin[1] + 4.0 + h(7) * 22.0 + fall * age + 1.5 * (age * 2.3 + h(8) * 6.28).sin().abs();
        // Tumbling: seen flat, tilted, then edge-on, and turned over.
        let spin = age * (1.6 + 1.6 * h(9)) + h(10) * 6.28;
        let turn = spin.sin();
        let shape: &[&str] = if turn.abs() > 0.6 {
            &["..##", ".###", "##d.", "d..."]
        } else if turn.abs() > 0.25 {
            &[".##", "##d", "d.."]
        } else {
            &["##d"]
        };
        let flip = spin.cos() < 0.0;
        let fade = (age / 0.25).min(1.0) * ((LIFE - age) / 1.2).min(1.0);
        let a = fade.clamp(0.0, 1.0);
        let col = COLORS[(h(11) * COLORS.len() as f32) as usize % COLORS.len()];
        let dark = [col[0] * 0.45, col[1] * 0.45, col[2] * 0.45];
        let (x, y) = (x.round(), y.round());
        for (row, line) in shape.iter().enumerate() {
            let n = line.len();
            for (i, ch) in line.bytes().enumerate() {
                let c = match ch {
                    b'#' => col,
                    b'd' => dark,
                    _ => continue,
                };
                let col_x = if flip { n - 1 - i } else { i };
                let mut q = Quad::solid([x + col_x as f32, y + row as f32, 1.0, 1.0], [c[0], c[1], c[2], a], clip);
                q.tone = tone;
                out.push(q);
            }
        }
    }
}

/// Leafiness of a B-E tile id (0 for anything else).
fn tile_leafiness(id: i32, sheet_tex: &dyn Fn(u8) -> TexId, leafy: Leafiness) -> f32 {
    if !(0..1024).contains(&id) {
        return 0.0;
    }
    let n = id % 256;
    let (sx, sy) = (((n / 128) * 8 + n % 8) * 32, ((n % 128) / 8) * 32);
    let tex = sheet_tex(5 + (id / 256) as u8);
    if tex == 0 {
        return 0.0;
    }
    leafy(tex, [sx as f32, sy as f32, 32.0, 32.0])
}

/// The map y (pixels) of the foot and the top of the plant a leafy tile
/// belongs to: the run of cells above and below it in its column holding a
/// leafy tile on layer 1 or 2. A tree's trunk is not leafy, so its crown
/// sways about the top of the trunk; a flower sways about its own foot.
fn plant_extent(map: &MapData, flags: &[i16], fx: &TileFx, leaf: &dyn Fn(i32) -> f32) -> (f32, f32) {
    let _ = flags;
    let [x, y] = fx.cell;
    let leafy_at = |dy: i64| {
        let yy = y as i64 + dy;
        if yy < 0 || yy >= map.ysize as i64 {
            return false;
        }
        (1..3).any(|z| {
            let id = map.data.get(x as usize + map.xsize * (yy as usize + map.ysize * z)).copied().unwrap_or(0) as i32;
            leaf(id) >= LEAFY
        })
    };
    let (mut below, mut above) = (0, 0);
    while below < 6 && leafy_at(below + 1) {
        below += 1;
    }
    while above < 6 && leafy_at(-(above + 1)) {
        above += 1;
    }
    let top = fx.world[1] - (above * 32) as f32;
    let foot = fx.world[1] + ((below + 1) * 32) as f32;
    (foot, top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_fall_now_and_then_and_stay_near_their_tree() {
        let amb = Ambience { leaves: 1.0, wind: 0.5, ..Default::default() };
        let mut seen = 0;
        for cell in 0..40u32 {
            for step in 0..90 {
                let t = step as f32 * 0.2;
                let mut a = Vec::new();
                falling_leaves([cell, 3], [100.0, 50.0], t, amb, [0.0; 4], [0.0; 4], &mut a);
                let mut b = Vec::new();
                falling_leaves([cell, 3], [100.0, 50.0], t, amb, [0.0; 4], [0.0; 4], &mut b);
                assert_eq!(a.len(), b.len(), "the same time gives the same leaves");
                for q in &a {
                    assert!(q.pos[0] > 80.0 && q.pos[0] < 260.0 && q.pos[1] > 50.0 && q.pos[1] < 160.0, "{:?}", q.pos);
                }
                seen += a.len();
            }
        }
        assert!(seen > 0, "some leaves fall");
        let mut none = Vec::new();
        falling_leaves([1, 1], [0.0; 2], 3.0, Ambience::default(), [0.0; 4], [0.0; 4], &mut none);
        assert!(none.is_empty(), "no leaves when leaves = 0");
    }

    fn at(key: u64, x: f32) -> Cmd {
        let mut q = Quad::image(1, [0.0; 4], [x, 0.0, 8.0, 8.0], [0.0; 4]);
        q.key = key;
        Cmd::Quad(q)
    }

    fn x_of(cmd: &Cmd) -> f32 {
        match cmd {
            Cmd::Quad(q) => q.pos[0],
            _ => panic!("not a quad"),
        }
    }

    #[test]
    fn blends_matching_keys_and_snaps_teleports() {
        let prev = [at(1, 0.0), at(2, 0.0), at(3, 0.0)];
        let curr = [at(1, 10.0), at(2, 500.0), at(4, 10.0)];
        let mut out = Vec::new();
        interpolate(&prev, &curr, 0.5, &mut out);
        assert_eq!(x_of(&out[0]), 5.0);
        assert_eq!(x_of(&out[1]), 500.0, "a large jump is not blended");
        assert_eq!(x_of(&out[2]), 10.0, "a new object appears in place");
    }

    #[test]
    fn attenuation_is_smooth_and_ends_at_the_radius() {
        assert_eq!(attenuation(0.0, 1.0), 1.0);
        assert_eq!(attenuation(1.0, 1.0), 0.0);
        assert_eq!(attenuation(1.5, 1.0), 0.0);
        let mut last = 1.0;
        for i in 1..=100 {
            let a = attenuation(i as f32 / 100.0, 1.0);
            assert!(a <= last && last - a < 0.03, "step {i}: {last} -> {a}");
            last = a;
        }
        // Near the rim the curve is flat, so there is no visible ring.
        assert!(attenuation(0.99, 1.0) < 0.001);
        assert!(attenuation(0.5, 2.0) < attenuation(0.5, 1.0));
        assert!(attenuation(0.5, 0.5) > attenuation(0.5, 1.0));
    }

    fn lit(id: u64, x: f32, intensity: f32, angle: f32) -> Light {
        Light {
            id,
            pos: [x, 10.0],
            radius: 64.0,
            color: [1.0, 0.5, 0.0],
            intensity,
            falloff: 1.0,
            cone: [angle, 0.5, 0.1],
            shadows: false,
            size: 4.0,
            ..Default::default()
        }
    }

    fn scene_light(offset: f32, lights: Vec<Light>) -> Cmd {
        Cmd::Lighting(Lighting {
            ambient: [0.2, 0.2, 0.2],
            glow: 0.5,
            shadow_length: 0.5,
            clip: [0.0, 0.0, 100.0, 100.0],
            offset: [offset, 0.0],
            occluders: Arc::new(vec![[0.0, 0.0, 32.0, 32.0]]),
            lights,
            ..Default::default()
        })
    }

    #[test]
    fn lights_blend_by_id() {
        let prev = [scene_light(0.0, vec![lit(1, 0.0, 1.0, 3.1), lit(2, 0.0, 1.0, 0.0)])];
        let curr = [scene_light(-10.0, vec![lit(1, 10.0, 0.0, -3.1), lit(2, 400.0, 1.0, 0.0), lit(3, 7.0, 1.0, 0.0)])];
        let mut out = Vec::new();
        interpolate(&prev, &curr, 0.5, &mut out);
        let Cmd::Lighting(l) = &out[0] else { panic!("not lighting") };
        assert_eq!(l.offset, [-5.0, 0.0]);
        assert_eq!(l.lights[0].pos, [5.0, 10.0]);
        assert_eq!(l.lights[0].intensity, 0.5);
        // 3.1 to -3.1 radians is a small turn through pi, not a full sweep.
        assert!((l.lights[0].cone[0].abs() - std::f32::consts::PI).abs() < 0.01, "{}", l.lights[0].cone[0]);
        assert_eq!(l.lights[1].pos, [400.0, 10.0], "a teleport is not blended");
        assert_eq!(l.lights[2].pos, [7.0, 10.0], "a new light appears in place");
        assert_eq!(l.occluders.len(), 1);
        // A frame with no lighting before it passes through unchanged.
        interpolate(&[], &curr, 0.5, &mut out);
        let (Cmd::Lighting(a), Cmd::Lighting(b)) = (&out[0], &curr[0]) else { panic!() };
        assert_eq!(a, b);
    }

    fn walker(id: u64, x: f32) -> Caster {
        Caster { id, tex: 1, src: [0.0, 0.0, 32.0, 32.0], feet: [x, 8.0], size: [32.0, 32.0] }
    }

    #[test]
    fn lighting_strengths_time_and_shapes_blend() {
        let window = |id, half_width, angle: f32| Light {
            id,
            cone: [angle, 0.0, 0.0],
            kind: LightKind::Shaft { half_width, glass: 32.0, rise: 0.0, spread: 0.1 },
            height: 96.0,
            ..Default::default()
        };
        let sky = |angle: f32, radius| Light { id: 9, cone: [angle, 0.0, 0.0], radius, kind: LightKind::Sun, ..Default::default() };
        let prev = Lighting {
            bounce: 0.0,
            bloom: 0.2,
            relief: 0.0,
            contact: 1.0,
            exposure: 1.0,
            saturation: 1.0,
            contrast: 0.8,
            time: 10.0,
            casters: vec![walker(1, 1.0), walker(2, 1.0)],
            lights: vec![window(1, 8.0, 1.0), sky(3.1, 40.0), lit(3, 0.0, 1.0, 0.0), Light { id: 4, height: 10.0, ..Default::default() }],
            ..Default::default()
        };
        let curr = Lighting {
            bounce: 1.0,
            bloom: 0.4,
            relief: 0.5,
            contact: 0.0,
            exposure: 2.0,
            saturation: 0.0,
            contrast: 1.2,
            time: 11.0,
            casters: vec![walker(1, 5.0), walker(2, 900.0), walker(3, 9.0)],
            lights: vec![window(1, 16.0, 2.0), sky(-3.1, 60.0), window(3, 16.0, 2.0), Light { id: 4, height: 30.0, ..Default::default() }],
            ..Default::default()
        };
        let l = blend_lighting(&prev, &curr, 0.5);
        assert_eq!((l.bounce, l.relief, l.contact, l.exposure, l.saturation), (0.5, 0.25, 0.5, 1.5, 0.5));
        assert!((l.bloom - 0.3).abs() < 1e-6 && (l.contrast - 1.0).abs() < 1e-6);
        assert_eq!(l.time, 10.5);
        let feet: Vec<[f32; 2]> = l.casters.iter().map(|c| c.feet).collect();
        assert_eq!(feet, vec![[3.0, 8.0], [900.0, 8.0], [9.0, 8.0]], "casters move between the ticks unless they jump");
        assert_eq!(l.lights[0].kind, LightKind::Shaft { half_width: 12.0, glass: 32.0, rise: 0.0, spread: 0.1 });
        assert!((l.lights[0].cone[0] - 1.5).abs() < 1e-5);
        // The sun turns the short way round, and its shadows lengthen.
        assert!((l.lights[1].cone[0].abs() - std::f32::consts::PI).abs() < 0.01);
        assert_eq!(l.lights[1].radius, 50.0);
        assert_eq!(l.lights[2], curr.lights[2], "a light that changed kind is not blended");
        assert_eq!(l.lights[3].height, 20.0);
        // A frame counter that starts over is taken as it is.
        let reset = Lighting { time: 0.0, ..curr.clone() };
        assert_eq!(blend_lighting(&prev, &reset, 0.5).time, 0.0);
    }

    #[test]
    fn expand_records_where_lighting_goes() {
        let cmds = [at(1, 0.0), scene_light(0.0, vec![]), at(2, 0.0)];
        let mut scratch = Scratch::default();
        let mut quads = Vec::new();
        expand(&cmds, &mut scratch, &mut quads);
        assert_eq!(quads.len(), 2);
        assert_eq!(scratch.lighting.len(), 1);
        assert_eq!(scratch.lighting[0].0, 1);
        expand(&cmds[..1], &mut scratch, &mut quads);
        assert!(scratch.lighting.is_empty());
    }
}
