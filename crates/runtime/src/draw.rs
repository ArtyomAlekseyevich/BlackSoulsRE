//! Script-facing drawing: bitmap storage and pixel operations, fonts, and
//! turning the scripts' per-frame object list into a display list.
//!
//! Bitmaps are addressed by number. The Ruby classes hold the number and call
//! in here; nothing in this module holds a Ruby object.

use magnus::{function, prelude::*, Error, RModule, RString, Ruby};
use rgx_bitmap::{Bitmap, FontStyle, Fonts, IRect, Rgba};
use rgx_core::vfs::Context;
use rgx_gfx::scene::{Blend, Cmd, Frame, Light, Lighting, Mix, Quad, Table, TilemapCmd, Upload};
use rgx_gfx::window::{window_quads, WindowParams};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::{vfs, with_host, IMAGE_EXTS};

struct Entry {
    /// Stored pixels: `scale` times the size scripts see in each direction.
    bmp: Bitmap,
    /// Stored pixels per logical pixel. Images loaded from files and screen
    /// snapshots are 1 (their pixels are the art); bitmaps scripts create
    /// empty get the configured detail scale; copies keep their source's.
    scale: u32,
    version: u64,
    uploaded: u64,
}

impl Entry {
    /// Size as the scripts see it.
    fn logical_size(&self) -> (u32, u32) {
        (self.bmp.width() / self.scale, self.bmp.height() / self.scale)
    }
}

struct State {
    bitmaps: HashMap<u32, Entry>,
    next: u32,
    fonts: Fonts,
    tables: HashMap<u32, Arc<Table>>,
    frees: Vec<u32>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        bitmaps: HashMap::new(),
        next: 1,
        fonts: Fonts::new(),
        tables: HashMap::new(),
        frees: Vec::new(),
    });
}

/// Releases requested by Ruby finalizers, which can run at awkward moments;
/// they are applied at the next frame instead of immediately.
static RELEASED: Mutex<Vec<(bool, u32)>> = Mutex::new(Vec::new());

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> IRect {
    IRect { x: x as i32, y: y as i32, w: w as i32, h: h as i32 }
}

fn rgba(packed: u32) -> Rgba {
    let [r, g, b, a] = packed.to_be_bytes();
    Rgba { r, g, b, a }
}

impl State {
    fn add(&mut self, bmp: Bitmap, scale: u32) -> u32 {
        let id = self.next;
        self.next += 1;
        self.bitmaps.insert(id, Entry { bmp, scale: scale.max(1), version: 1, uploaded: 0 });
        id
    }

    /// Runs a pixel operation on bitmap `id` and marks it changed. The
    /// operation also gets the bitmap's scale, to map logical coordinates.
    fn edit(&mut self, id: u32, f: impl FnOnce(&mut Bitmap, i32)) {
        if let Some(e) = self.bitmaps.get_mut(&id) {
            f(&mut e.bmp, e.scale as i32);
            e.version += 1;
        }
    }

    /// Like `edit`, with a second bitmap to read from (which may be the same
    /// one); both scales are passed, destination first.
    fn edit_from(&mut self, id: u32, src: u32, f: impl FnOnce(&mut Bitmap, i32, &Bitmap, i32)) {
        let Some(mut dst) = self.bitmaps.remove(&id) else { return };
        let ds = dst.scale as i32;
        if src == id {
            let copy = dst.bmp.clone();
            f(&mut dst.bmp, ds, &copy, ds);
        } else if let Some(s) = self.bitmaps.get(&src) {
            f(&mut dst.bmp, ds, &s.bmp, s.scale as i32);
        }
        dst.version += 1;
        self.bitmaps.insert(id, dst);
    }
}

/// Largest texture side the renderer can rely on.
const MAX_SIDE: u32 = 8192;

fn bmp_new(w: u32, h: u32) -> u32 {
    let scale = SCALE.get().max(1);
    // A bitmap too large to keep at the detail scale stays at scale 1 rather
    // than becoming a texture the GPU cannot hold.
    let scale = if w.saturating_mul(scale) > MAX_SIDE || h.saturating_mul(scale) > MAX_SIDE { 1 } else { scale };
    state(|s| s.add(Bitmap::new(w * scale, h * scale), scale))
}

thread_local! {
    /// The map the player is on, which selects per-map file overrides.
    static MAP_ID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

thread_local! {
    static SCALE: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
}

/// Sets the detail multiplier for script-drawn bitmaps. Call before any exist.
pub fn set_scale(scale: u32) {
    SCALE.set(scale);
}

fn has_overrides(map: Option<u32>) -> bool {
    let Some(id) = map else { return false };
    let prefix = format!("maps/{id:03}/");
    vfs().entries().iter().any(|(path, _)| path.to_lowercase().starts_with(&prefix))
}

/// Records a map change. Returns true when either map has overrides, so the
/// caller knows cached images may now be the wrong ones.
fn set_map(id: u32) -> bool {
    let old = MAP_ID.replace(Some(id));
    old != Some(id) && (has_overrides(old) || has_overrides(Some(id)))
}

fn bmp_load(path: String) -> Option<(u32, u32, u32)> {
    let context = Context { map_id: MAP_ID.get() };
    let found = vfs().resolve(&path, IMAGE_EXTS, context)?;
    let bytes = vfs().read(&found).ok()?;
    match Bitmap::decode(&bytes) {
        Ok(bmp) => {
            let (w, h) = (bmp.width(), bmp.height());
            Some((state(|s| s.add(bmp, 1)), w, h))
        }
        Err(e) => {
            with_host(|h| h.log(&format!("could not decode {path}: {e}")));
            None
        }
    }
}

fn bmp_dup(id: u32) -> u32 {
    state(|s| match s.bitmaps.get(&id).map(|e| (e.bmp.clone(), e.scale)) {
        Some((copy, scale)) => s.add(copy, scale),
        None => 0,
    })
}

fn bmp_free(id: u32) {
    RELEASED.lock().unwrap().push((false, id));
}

fn table_free(id: u32) {
    RELEASED.lock().unwrap().push((true, id));
}

/// Copies logical `src_rect` of `src` (stored at scale `ss`) onto logical
/// `dst_rect` of `dst` (stored at scale `ds`).
///
/// Resampling rule:
/// - Same logical size (`blt`, or a `stretch_blt` that does not resize):
///   only the storage scale can differ. Same scales copy pixels exactly as at
///   scale 1. Enlarging (e.g. image art into a detailed bitmap) uses nearest
///   neighbour, so every art pixel becomes a crisp block. Shrinking (detail
///   into a scale-1 bitmap) uses the bilinear path, which averages.
/// - Different logical sizes: the script asked for a smooth stretch, so the
///   bilinear path is used whatever the scales are, as at scale 1.
#[allow(clippy::too_many_arguments)]
fn blit(dst: &mut Bitmap, ds: i32, dst_rect: IRect, src: &Bitmap, ss: i32, src_rect: IRect, op: u8) {
    let (d, s) = (dst_rect.scaled(ds), src_rect.scaled(ss));
    if dst_rect.w == src_rect.w && dst_rect.h == src_rect.h {
        if ds == ss {
            dst.blt(d.x, d.y, src, s, op);
        } else if ds > ss {
            dst.stretch_blt_nearest(d, src, s, op);
        } else {
            dst.stretch_blt(d, src, s, op);
        }
    } else {
        dst.stretch_blt(d, src, s, op);
    }
}

#[allow(clippy::too_many_arguments)]
fn bmp_blt(id: u32, x: f64, y: f64, src: u32, sx: f64, sy: f64, sw: f64, sh: f64, opacity: f64) {
    let op = opacity.clamp(0.0, 255.0) as u8;
    let sr = rect(sx, sy, sw, sh);
    let dr = IRect::new(x as i32, y as i32, sr.w, sr.h);
    state(|s| s.edit_from(id, src, |d, ds, b, ss| blit(d, ds, dr, b, ss, sr, op)));
}

#[allow(clippy::too_many_arguments)]
fn bmp_stretch_blt(
    id: u32, dx: f64, dy: f64, dw: f64, dh: f64,
    src: u32, sx: f64, sy: f64, sw: f64, sh: f64, opacity: f64,
) {
    let op = opacity.clamp(0.0, 255.0) as u8;
    let (dr, sr) = (rect(dx, dy, dw, dh), rect(sx, sy, sw, sh));
    if dr.w <= 0 || dr.h <= 0 || sr.w <= 0 || sr.h <= 0 {
        return;
    }
    state(|s| s.edit_from(id, src, |d, ds, b, ss| blit(d, ds, dr, b, ss, sr, op)));
}

fn bmp_fill(id: u32, x: f64, y: f64, w: f64, h: f64, color: u32) {
    state(|s| s.edit(id, |b, k| b.fill_rect(rect(x, y, w, h).scaled(k), rgba(color))));
}

#[allow(clippy::too_many_arguments)]
fn bmp_gradient(id: u32, x: f64, y: f64, w: f64, h: f64, c1: u32, c2: u32, vertical: bool) {
    state(|s| {
        s.edit(id, |b, k| b.gradient_fill_rect(rect(x, y, w, h).scaled(k), rgba(c1), rgba(c2), vertical))
    });
}

fn bmp_clear(id: u32) {
    state(|s| s.edit(id, |b, _| b.clear()));
}

fn bmp_clear_rect(id: u32, x: f64, y: f64, w: f64, h: f64) {
    state(|s| s.edit(id, |b, k| b.clear_rect(rect(x, y, w, h).scaled(k))));
}

/// Reads the stored pixel at the top-left of the logical pixel's block.
fn bmp_get_pixel(id: u32, x: f64, y: f64) -> (u8, u8, u8, u8) {
    state(|s| {
        let c = s
            .bitmaps
            .get(&id)
            .map(|e| {
                let k = e.scale as i32;
                e.bmp.get_pixel((x as i32).saturating_mul(k), (y as i32).saturating_mul(k))
            })
            .unwrap_or_default();
        (c.r, c.g, c.b, c.a)
    })
}

/// Whether the cell x, y, w, h of bitmap `id` shows something solid enough
/// to cast a shadow (`lights::casts_shadow`).
fn light_caster(id: u32, x: f64, y: f64, w: f64, h: f64) -> bool {
    state(|s| {
        let Some(e) = s.bitmaps.get(&id) else { return false };
        let src = [x, y, w, h].map(|v| v.max(0.0) as u32 * e.scale);
        rgx_core::lights::casts_shadow(e.bmp.data(), e.bmp.width(), src)
    })
}

/// Sets the whole block of stored pixels behind one logical pixel.
fn bmp_set_pixel(id: u32, x: f64, y: f64, color: u32) {
    state(|s| s.edit(id, |b, k| b.fill_rect(IRect::new(x as i32, y as i32, 1, 1).scaled(k), rgba(color))));
}

fn bmp_hue(id: u32, hue: f64) {
    state(|s| s.edit(id, |b, _| b.hue_change(hue as i32)));
}

/// The blur radius grows with the scale so the softening covers the same
/// logical area (a 3x3 logical box is about (2S+1)^2 stored pixels).
fn bmp_blur(id: u32) {
    state(|s| s.edit(id, |b, k| b.blur_radius(k as u32)));
}

/// Rotation about the centre does not depend on the pixel density.
fn bmp_radial_blur(id: u32, angle: f64, division: f64) {
    state(|s| s.edit(id, |b, _| b.radial_blur(angle as i32, division as i32)));
}

/// Flag bits: 1 bold, 2 italic, 4 outline, 8 shadow.
fn style(names: Vec<String>, size: f64, flags: u32, color: u32, out_color: u32) -> FontStyle {
    FontStyle {
        names,
        size: size.max(1.0) as u32,
        bold: flags & 1 != 0,
        italic: flags & 2 != 0,
        outline: flags & 4 != 0,
        shadow: flags & 8 != 0,
        color: rgba(color),
        out_color: rgba(out_color),
    }
}

#[allow(clippy::too_many_arguments)]
fn bmp_draw_text(
    id: u32, x: f64, y: f64, w: f64, h: f64, text: String, align: u32,
    names: Vec<String>, size: f64, flags: u32, color: u32, out_color: u32,
) {
    let style = style(names, size, flags, color, out_color);
    state(|s| {
        let State { bitmaps, fonts, .. } = s;
        if let Some(e) = bitmaps.get_mut(&id) {
            // Rect and font size are scaled inside, so glyphs are rasterised
            // at the stored resolution rather than enlarged afterwards.
            fonts.draw_text_scaled(&mut e.bmp, rect(x, y, w, h), &text, align.min(2) as u8, &style, e.scale);
            e.version += 1;
        }
    });
}

/// Always measured at logical size (scale 1), so layout code gets the same
/// numbers at every detail scale. Drawing at scale S may come out a pixel or
/// so different from S times this width because glyph advances are rounded
/// at a different size; `Fonts::draw_text_scaled` keeps such text inside its
/// rectangle by squeezing it, exactly as it does for over-wide text at scale 1.
fn bmp_text_size(text: String, names: Vec<String>, size: f64, flags: u32) -> (u32, u32) {
    let style = style(names, size, flags, 0, 0);
    state(|s| s.fonts.text_size(&style, &text))
}

fn font_exist(name: String) -> bool {
    state(|s| s.fonts.has(&name))
}

/// Receives a table as packed little-endian 16-bit integers.
fn table_set(id: u32, xsize: usize, ysize: usize, zsize: usize, packed: RString) {
    // Safety: the bytes are copied out before any Ruby code can run.
    let bytes = unsafe { packed.as_slice() };
    let data = bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    state(|s| s.tables.insert(id, Arc::new(Table { xsize, ysize, zsize, data })));
}

/// Registers every font the game ships in its `Fonts` folder.
pub fn load_fonts() {
    for (path, found) in vfs().entries() {
        let lower = path.to_lowercase();
        if !lower.starts_with("fonts/") || !(lower.ends_with(".ttf") || lower.ends_with(".otf")) {
            continue;
        }
        let Ok(bytes) = vfs().read(&found) else { continue };
        match state(|s| s.fonts.add_font(bytes)) {
            Ok(family) => with_host(|h| h.log(&format!("font: {family} ({path})"))),
            Err(e) => with_host(|h| h.log(&format!("font {path} skipped: {e}"))),
        }
    }
}

struct Reader<'a> {
    v: &'a [f64],
    i: usize,
}

impl Reader<'_> {
    fn f(&mut self) -> f32 {
        let x = self.v.get(self.i).copied().unwrap_or(0.0);
        self.i += 1;
        x as f32
    }
    fn u(&mut self) -> u32 {
        self.f().max(0.0) as u32
    }
    fn f2(&mut self) -> [f32; 2] {
        [self.f(), self.f()]
    }
    fn f4(&mut self) -> [f32; 4] {
        [self.f(), self.f(), self.f(), self.f()]
    }
    /// Four values in 0..255 scaled to 0..1 (or -1..1 for tones).
    fn unit4(&mut self) -> [f32; 4] {
        self.f4().map(|x| x / 255.0)
    }
}

/// Record type of a lighting command (`RGX::Lights#rgx_emit` in light.rb).
const LIGHTING: u32 = 16;

/// Field order: ambient r g b (multipliers), glow, shadow length, clip x y w
/// h, offset x y, map width and height, bounce, bloom, relief, contact,
/// exposure, saturation, contrast, time, occluder count, then x y w h
/// each, face count, then x y w h each, caster count, then per caster: id,
/// feet x y, bitmap, cell x y w h; light count, then per light: id, x, y, radius, r g b
/// (0..255), intensity, falloff, cone direction, half spread and softness
/// (radians), shadows (0/1), size, height, kind (0 point, 1 shaft, 2 sun)
/// and the shaft's half width, glass, rise and spread, the bitmap that
/// shapes its pane and the pane's width (0 for other kinds, and for a
/// shaft whose pane is a plain rectangle).
fn decode_lighting(r: &mut Reader) -> Lighting {
    use rgx_gfx::scene::{Caster, LightKind};
    let ambient = [r.f(), r.f(), r.f()];
    let glow = r.f();
    let shadow_length = r.f();
    let clip = r.f4();
    let offset = r.f2();
    let map_size = r.f2();
    let [bounce, bloom, relief, contact] = r.f4();
    let [exposure, saturation, contrast, time] = r.f4();
    let [wind, blend_ground, clouds, motes] = r.f4();
    let water = r.u() != 0;
    let leaves = r.f();
    let [fog_density, fr, fg, fb] = r.f4();
    let [fog_scale, fog_speed, fog_height, fog_glow] = r.f4();
    let fog = rgx_gfx::scene::Fog {
        density: fog_density.clamp(0.0, 1.0),
        color: [fr / 255.0, fg / 255.0, fb / 255.0],
        scale: fog_scale.max(0.1),
        speed: fog_speed.max(0.0),
        height: fog_height.max(0.0) * 32.0,
        glow: fog_glow.max(0.0),
    };
    let ambience = rgx_gfx::scene::Ambience {
        wind: wind.clamp(0.0, 1.0),
        blend_ground: blend_ground != 0.0,
        clouds: clouds.clamp(0.0, 1.0),
        motes: match motes as u32 {
            1 => rgx_gfx::scene::MoteKind::Pollen,
            2 => rgx_gfx::scene::MoteKind::Fireflies,
            _ => rgx_gfx::scene::MoteKind::None,
        },
        water,
        leaves: leaves.clamp(0.0, 1.0),
    };
    // Counts are bounded by what is left, so a bad stream cannot allocate.
    let left = |r: &Reader, per: usize| (r.v.len().saturating_sub(r.i)) / per;
    let n = (r.u() as usize).min(left(r, 4));
    let occluders = (0..n).map(|_| r.f4()).collect();
    let n = (r.u() as usize).min(left(r, 4));
    let faces = (0..n).map(|_| r.f4()).collect();
    let n = (r.u() as usize).min(left(r, 8));
    let casters = (0..n)
        .map(|_| Caster { id: r.f() as u64, feet: r.f2(), tex: r.u(), src: r.f4(), size: [0.0; 2] })
        .map(|c| Caster { size: [c.src[2], c.src[3]], ..c })
        .collect();
    let n = (r.u() as usize).min(left(r, 22));
    let lights = (0..n)
        .map(|_| {
            let mut l = Light {
                id: r.f() as u64,
                pos: r.f2(),
                radius: r.f(),
                color: [r.f() / 255.0, r.f() / 255.0, r.f() / 255.0],
                intensity: r.f(),
                falloff: r.f(),
                cone: [r.f(), r.f(), r.f()],
                shadows: r.u() != 0,
                size: r.f(),
                height: r.f(),
                kind: LightKind::Point,
                pane: 0,
                pane_width: 0.0,
            };
            let kind = r.u();
            let [half_width, glass, rise, spread] = r.f4();
            l.pane = r.u();
            l.pane_width = r.f();
            l.kind = match kind {
                1 => LightKind::Shaft { half_width, glass, rise, spread },
                2 => LightKind::Sun,
                _ => LightKind::Point,
            };
            l
        })
        .collect();
    Lighting {
        ambient,
        glow,
        shadow_length,
        clip,
        offset,
        map_size,
        occluders: Arc::new(occluders),
        faces: Arc::new(faces),
        lights,
        casters,
        bounce,
        bloom,
        relief,
        contact,
        exposure,
        saturation,
        contrast,
        time,
        ambience,
        fog,
    }
}

/// Decodes the flat number stream the scripts build each frame.
/// The field order here is the contract with `RGX.build_scene` in the prelude.
fn decode(s: &State, values: &[f64]) -> Vec<Cmd> {
    let mut r = Reader { v: values, i: 0 };
    let mut cmds = Vec::new();
    let mut parts = Vec::new();
    while r.i < values.len() {
        match r.u() {
            0 => {
                let key = r.f() as u64;
                let tex = r.u();
                let mut src = r.f4();
                let pos = r.f2();
                let mut origin = r.f2();
                let mut size = r.f2();
                let scale = r.f2();
                let angle = r.f();
                let opacity = r.f() / 255.0;
                let blend = match r.u() {
                    1 => Blend::Add,
                    2 => Blend::Sub,
                    _ => Blend::Normal,
                };
                let color = r.unit4();
                let tone = r.unit4();
                let clip = r.f4();
                let wrap = r.u() != 0;
                let wrap_off = r.f2();
                let mirror = r.u() != 0;
                let bush = [r.f(), r.f() / 255.0];
                if tex != 0 {
                    let Some(e) = s.bitmaps.get(&tex) else { continue };
                    // Logical size: `src` rectangles are in logical texels.
                    let (bw, bh) = e.logical_size();
                    let (bw, bh) = (bw as f32, bh as f32);
                    if wrap {
                        src = [0.0, 0.0, bw, bh];
                    } else {
                        // A source rectangle reaching past the bitmap shows
                        // only the part that exists, without moving it.
                        let x0 = src[0].max(0.0);
                        let y0 = src[1].max(0.0);
                        let x1 = (src[0] + src[2]).min(bw);
                        let y1 = (src[1] + src[3]).min(bh);
                        if x1 <= x0 || y1 <= y0 {
                            continue;
                        }
                        origin = [origin[0] - (x0 - src[0]), origin[1] - (y0 - src[1])];
                        src = [x0, y0, x1 - x0, y1 - y0];
                        size = [src[2], src[3]];
                    }
                }
                cmds.push(Cmd::Quad(Quad {
                    key,
                    tex,
                    src,
                    pos,
                    origin,
                    size,
                    scale,
                    angle,
                    opacity,
                    blend,
                    color,
                    tone,
                    clip,
                    wrap: wrap.then_some(wrap_off),
                    mirror,
                    bush,
                    fx: Default::default(),
                }));
            }
            1 => {
                let key = r.f() as u64;
                let above = r.u() != 0;
                let (map, flags) = (r.u(), r.u());
                let mut tex = [0; 9];
                for t in &mut tex {
                    *t = r.u();
                    if !s.bitmaps.contains_key(t) {
                        *t = 0;
                    }
                }
                let (ox, oy) = (r.f(), r.f());
                let offset = r.f2();
                let view = r.f2();
                let clip = r.f4();
                let anim = r.u();
                let tone = r.unit4();
                let (Some(map), Some(flags)) = (s.tables.get(&map), s.tables.get(&flags)) else { continue };
                cmds.push(Cmd::Tilemap(TilemapCmd {
                    key,
                    above,
                    map: map.clone(),
                    flags: flags.clone(),
                    tex,
                    ox,
                    oy,
                    offset,
                    view,
                    clip,
                    anim,
                    tone,
                }));
            }
            2 => {
                let key = r.f() as u64;
                let [x, y, w, h] = r.f4();
                let (skin, contents) = (r.u(), r.u());
                let p = WindowParams {
                    key,
                    x,
                    y,
                    w,
                    h,
                    skin: if s.bitmaps.contains_key(&skin) { skin } else { 0 },
                    contents: if s.bitmaps.contains_key(&contents) { contents } else { 0 },
                    contents_size: r.f2(),
                    cursor: r.f4(),
                    ox: r.f(),
                    oy: r.f(),
                    padding: r.f(),
                    padding_bottom: r.f(),
                    opacity: r.f() / 255.0,
                    back_opacity: r.f() / 255.0,
                    contents_opacity: r.f() / 255.0,
                    openness: r.f() / 255.0,
                    tone: r.unit4(),
                    cursor_opacity: r.f() / 255.0,
                    pause: r.u() != 0,
                    pause_frame: r.u(),
                    arrows: r.u() != 0,
                    clip: r.f4(),
                };
                parts.clear();
                window_quads(&p, &mut parts);
                cmds.extend(parts.drain(..).map(Cmd::Quad));
            }
            LIGHTING => cmds.push(Cmd::Lighting(decode_lighting(&mut r))),
            _ => break,
        }
    }
    cmds
}

/// Builds a frame from the packed stream, with uploads for changed bitmaps.
fn frame(packed: RString, width: u32, height: u32, brightness: f64, rate: u32, mask: u32) -> Frame {
    // Safety: the bytes are copied out before any Ruby code can run.
    let values: Vec<f64> = unsafe { packed.as_slice() }
        .chunks_exact(8)
        .map(|c| f64::from_le_bytes(c.try_into().unwrap()))
        .collect();
    state(|s| {
        for (is_table, id) in RELEASED.lock().unwrap().drain(..) {
            if is_table {
                s.tables.remove(&id);
            } else if s.bitmaps.remove(&id).is_some() {
                s.frees.push(id);
            }
        }
        let cmds = decode(s, &values);
        let mut used: Vec<u32> = vec![mask];
        for cmd in &cmds {
            match cmd {
                Cmd::Quad(q) => used.push(q.tex),
                Cmd::Tilemap(t) => used.extend(t.tex),
                Cmd::Lighting(l) => {
                    used.extend(l.lights.iter().map(|l| l.pane));
                    used.extend(l.casters.iter().map(|c| c.tex));
                }
            }
        }
        used.sort_unstable();
        used.dedup();
        let mut uploads = Vec::new();
        for id in used {
            let Some(e) = s.bitmaps.get_mut(&id) else { continue };
            if e.uploaded != e.version {
                e.uploaded = e.version;
                uploads.push(Upload {
                    id,
                    width: e.bmp.width(),
                    height: e.bmp.height(),
                    pixels: Arc::new(e.bmp.data().to_vec()),
                    scale: e.scale,
                });
            }
        }
        Frame {
            width,
            height,
            cmds,
            uploads,
            frees: std::mem::take(&mut s.frees),
            brightness: (brightness / 255.0) as f32,
            rate,
            capture_freeze: false,
            mix: None,
        }
    })
}

/// Ends a tick. `mix_t` below zero means no transition is in progress.
#[allow(clippy::too_many_arguments)]
fn present(
    packed: RString, width: u32, height: u32, brightness: f64, rate: u32,
    wait: bool, mix_t: f64, mask: u32, vague: f64,
) -> bool {
    let mut f = frame(packed, width, height, brightness, rate, mask);
    if mix_t >= 0.0 {
        f.mix = Some(Mix { t: mix_t as f32, mask, vague: (vague / 256.0) as f32 });
    }
    with_host(|h| h.present(f, wait))
}

/// Shows the current state once and keeps that image for a transition.
fn freeze_frame(packed: RString, width: u32, height: u32, brightness: f64, rate: u32) -> bool {
    let mut f = frame(packed, width, height, brightness, rate, 0);
    f.capture_freeze = true;
    with_host(|h| h.present(f, false))
}

/// Renders the current state into a new bitmap and returns its number.
fn snapshot(packed: RString, width: u32, height: u32) -> u32 {
    let f = frame(packed, width, height, 255.0, 60, 0);
    let pixels = with_host(|h| h.snapshot(f));
    let bmp = if pixels.len() == (width * height * 4) as usize {
        Bitmap::from_rgba(width, height, pixels)
    } else {
        Bitmap::new(width, height)
    };
    // Snapshots are rendered at logical size, so they are scale-1 bitmaps.
    state(|s| s.add(bmp, 1))
}

pub fn define(_ruby: &Ruby, m: RModule) -> Result<(), Error> {
    m.define_singleton_method("bmp_new", function!(bmp_new, 2))?;
    m.define_singleton_method("bmp_load", function!(bmp_load, 1))?;
    m.define_singleton_method("set_map", function!(set_map, 1))?;
    m.define_singleton_method("bmp_dup", function!(bmp_dup, 1))?;
    m.define_singleton_method("bmp_free", function!(bmp_free, 1))?;
    m.define_singleton_method("table_free", function!(table_free, 1))?;
    m.define_singleton_method("bmp_blt", function!(bmp_blt, 9))?;
    m.define_singleton_method("bmp_stretch_blt", function!(bmp_stretch_blt, 11))?;
    m.define_singleton_method("bmp_fill", function!(bmp_fill, 6))?;
    m.define_singleton_method("bmp_gradient", function!(bmp_gradient, 8))?;
    m.define_singleton_method("bmp_clear", function!(bmp_clear, 1))?;
    m.define_singleton_method("bmp_clear_rect", function!(bmp_clear_rect, 5))?;
    m.define_singleton_method("bmp_get_pixel", function!(bmp_get_pixel, 3))?;
    m.define_singleton_method("light_caster", function!(light_caster, 5))?;
    m.define_singleton_method("bmp_set_pixel", function!(bmp_set_pixel, 4))?;
    m.define_singleton_method("bmp_hue", function!(bmp_hue, 2))?;
    m.define_singleton_method("bmp_blur", function!(bmp_blur, 1))?;
    m.define_singleton_method("bmp_radial_blur", function!(bmp_radial_blur, 3))?;
    m.define_singleton_method("bmp_draw_text", function!(bmp_draw_text, 12))?;
    m.define_singleton_method("bmp_text_size", function!(bmp_text_size, 4))?;
    m.define_singleton_method("font_exist", function!(font_exist, 1))?;
    m.define_singleton_method("table_set", function!(table_set, 5))?;
    m.define_singleton_method("present", function!(present, 9))?;
    m.define_singleton_method("freeze_frame", function!(freeze_frame, 5))?;
    m.define_singleton_method("snapshot", function!(snapshot, 3))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each test runs on its own thread, so the thread-local state is fresh.
    fn scaled(scale: u32) {
        set_scale(scale);
    }

    fn stored(id: u32) -> (Bitmap, u32) {
        state(|s| {
            let e = &s.bitmaps[&id];
            (e.bmp.clone(), e.scale)
        })
    }

    #[test]
    fn new_bitmaps_take_the_scale_and_rects_map_to_blocks() {
        scaled(2);
        let id = bmp_new(10, 6);
        let (b, k) = stored(id);
        assert_eq!((b.width(), b.height(), k), (20, 12, 2));
        assert_eq!(state(|s| s.bitmaps[&id].logical_size()), (10, 6));
        bmp_fill(id, 1.0, 2.0, 3.0, 1.0, 0xff0000ff);
        let (b, _) = stored(id);
        for y in 0..12 {
            for x in 0..20 {
                let inside = (2..8).contains(&x) && (4..6).contains(&y);
                assert_eq!(b.get_pixel(x, y).a == 255, inside, "({x},{y})");
            }
        }
        bmp_clear_rect(id, 2.0, 2.0, 1.0, 1.0);
        let (b, _) = stored(id);
        assert_eq!(b.get_pixel(4, 4).a, 0);
        assert_eq!(b.get_pixel(5, 5).a, 0);
        assert_eq!(b.get_pixel(3, 5).a, 255);
        assert_eq!(b.get_pixel(6, 4).a, 255);
    }

    #[test]
    fn get_and_set_pixel_round_trip_at_scale_two() {
        scaled(2);
        let id = bmp_new(4, 4);
        bmp_set_pixel(id, 3.0, 1.0, 0x11223344);
        assert_eq!(bmp_get_pixel(id, 3.0, 1.0), (0x11, 0x22, 0x33, 0x44));
        assert_eq!(bmp_get_pixel(id, 2.0, 1.0), (0, 0, 0, 0));
        let (b, _) = stored(id);
        let painted: Vec<(i32, i32)> =
            (0..8).flat_map(|y| (0..8).map(move |x| (x, y))).filter(|&(x, y)| b.get_pixel(x, y).a > 0).collect();
        assert_eq!(painted, vec![(6, 2), (7, 2), (6, 3), (7, 3)]);
        // Off the bitmap: ignored and transparent.
        bmp_set_pixel(id, 4.0, 0.0, 0xffffffff);
        assert_eq!(bmp_get_pixel(id, -1.0, 0.0), (0, 0, 0, 0));
    }

    #[test]
    fn image_art_blts_into_a_scaled_bitmap_as_crisp_blocks() {
        scaled(3);
        let mut art = Bitmap::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                art.set_pixel(x, y, Rgba::new(x as u8 * 60, y as u8 * 60, 9, 255));
            }
        }
        let art_id = state(|s| s.add(art.clone(), 1));
        let id = bmp_new(8, 8);
        bmp_blt(id, 2.0, 1.0, art_id, 1.0, 1.0, 3.0, 2.0, 255.0);
        let (b, _) = stored(id);
        for y in 0..24 {
            for x in 0..24 {
                let (lx, ly) = (x / 3, y / 3);
                let want = if (2..5).contains(&lx) && (1..3).contains(&ly) {
                    art.get_pixel(lx - 2 + 1, ly - 1 + 1)
                } else {
                    Rgba::default()
                };
                assert_eq!(b.get_pixel(x, y), want, "({x},{y})");
            }
        }
        // Copies keep the scale; a scaled bitmap back into art averages down.
        let copy = bmp_dup(id);
        assert_eq!(stored(copy).1, 3);
        let flat = state(|s| s.add(Bitmap::new(8, 8), 1));
        bmp_blt(flat, 0.0, 0.0, id, 0.0, 0.0, 8.0, 8.0, 255.0);
        assert_eq!(stored(flat).0.get_pixel(3, 2), art.get_pixel(2, 2));
    }

    #[test]
    fn scale_one_is_unchanged() {
        scaled(1);
        let id = bmp_new(5, 5);
        let (b, k) = stored(id);
        assert_eq!((b.width(), k), (5, 1));
        bmp_set_pixel(id, 2.0, 3.0, 0xffffffff);
        let (b, _) = stored(id);
        assert_eq!(b.data().iter().filter(|&&v| v == 255).count(), 4);
        assert_eq!(b.get_pixel(2, 3), Rgba::new(255, 255, 255, 255));
    }

    #[test]
    fn lighting_record_round_trips() {
        use rgx_gfx::scene::LightKind;
        #[rustfmt::skip]
        let values: Vec<f64> = vec![
            16.0, 0.25, 0.5, 0.75, 0.4, 0.6, 0.0, 0.0, 640.0, 480.0, -32.0, -64.0, 960.0, 800.0,
            0.5, 0.3, 0.2, 0.35, 1.25, 0.9, 1.1, 1234.0,
            // Ambience: wind, ground blend, clouds, motes (fireflies), water.
            0.5, 1.0, 0.25, 2.0, 1.0, 0.75,
            // Fog: density, colour, scale, speed, height (tiles), glow.
            0.4, 255.0, 0.0, 51.0, 2.0, 0.5, 1.5, 0.75,
            2.0, 0.0, 0.0, 32.0, 64.0, 96.0, 0.0, 64.0, 32.0,
            1.0, 0.0, 32.0, 32.0, 32.0,
            1.0, 12.0, 100.0, 182.0, 4.0, 32.0, 96.0, 32.0, 48.0,
            3.0,
            7.0, 100.0, 120.0, 96.0, 255.0, 0.0, 51.0, 1.5, 2.0, 1.0, 0.5, 0.25, 1.0, 6.0, 48.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            8.0, 200.0, 64.0, 160.0, 255.0, 255.0, 255.0, 0.5, 0.6, 1.5, 0.0, 0.0, 0.0, 16.0, 96.0, 1.0, 24.0, 64.0, 32.0, 0.125, 5.0, 32.0,
            9.0, 0.0, 0.0, 48.0, 255.0, 255.0, 255.0, 1.0, 1.0, 1.75, 0.0, 0.0, 1.0, 6.0, 32.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            // A quad after it still decodes.
            0.0, 3.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 255.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 255.0,
        ];
        let cmds = state(|s| decode(s, &values));
        assert_eq!(cmds.len(), 2);
        let Cmd::Lighting(l) = &cmds[0] else { panic!("not lighting") };
        assert_eq!(l.ambient, [0.25, 0.5, 0.75]);
        assert_eq!((l.glow, l.shadow_length), (0.4, 0.6));
        assert_eq!(l.clip, [0.0, 0.0, 640.0, 480.0]);
        assert_eq!(l.offset, [-32.0, -64.0]);
        assert_eq!(l.map_size, [960.0, 800.0]);
        assert_eq!((l.bounce, l.bloom, l.relief, l.contact), (0.5, 0.3, 0.2, 0.35));
        assert_eq!((l.exposure, l.saturation, l.contrast, l.time), (1.25, 0.9, 1.1, 1234.0));
        let amb = rgx_gfx::scene::Ambience {
            wind: 0.5,
            blend_ground: true,
            clouds: 0.25,
            motes: rgx_gfx::scene::MoteKind::Fireflies,
            water: true,
            leaves: 0.75,
        };
        assert_eq!(l.ambience, amb);
        let fog = rgx_gfx::scene::Fog { density: 0.4, color: [1.0, 0.0, 0.2], scale: 2.0, speed: 0.5, height: 48.0, glow: 0.75 };
        assert_eq!(l.fog, fog);
        assert_eq!(*l.occluders, vec![[0.0, 0.0, 32.0, 64.0], [96.0, 0.0, 64.0, 32.0]]);
        assert_eq!(*l.faces, vec![[0.0, 32.0, 32.0, 32.0]]);
        let walker = rgx_gfx::scene::Caster { id: 12, tex: 4, src: [32.0, 96.0, 32.0, 48.0], feet: [100.0, 182.0], size: [32.0, 48.0] };
        assert_eq!(l.casters, vec![walker]);
        let point = Light {
            id: 7,
            pos: [100.0, 120.0],
            radius: 96.0,
            color: [1.0, 0.0, 0.2],
            intensity: 1.5,
            falloff: 2.0,
            cone: [1.0, 0.5, 0.25],
            shadows: true,
            size: 6.0,
            height: 48.0,
            kind: LightKind::Point,
            pane: 0,
            pane_width: 0.0,
        };
        let shaft = Light {
            id: 8,
            pos: [200.0, 64.0],
            radius: 160.0,
            color: [1.0, 1.0, 1.0],
            intensity: 0.5,
            falloff: 0.6,
            cone: [1.5, 0.0, 0.0],
            shadows: false,
            size: 16.0,
            height: 96.0,
            kind: LightKind::Shaft { half_width: 24.0, glass: 64.0, rise: 32.0, spread: 0.125 },
            pane: 5,
            pane_width: 32.0,
        };
        let sun = Light {
            id: 9,
            pos: [0.0, 0.0],
            radius: 48.0,
            cone: [1.75, 0.0, 0.0],
            shadows: true,
            kind: LightKind::Sun,
            ..Default::default()
        };
        assert_eq!(l.lights, vec![point, shaft, sun]);
        assert!(matches!(&cmds[1], Cmd::Quad(q) if q.key == 3));
        // Counts larger than the stream are cut short, not trusted.
        let head = [16.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0];
        for tail in [vec![1e9], vec![0.0, 1e9], vec![0.0, 0.0, 1e9], vec![0.0, 0.0, 0.0, 1e9]] {
            let cmds = state(|s| decode(s, &[&head[..], &tail[..]].concat()));
            let Cmd::Lighting(l) = &cmds[0] else { panic!("not lighting") };
            assert!(l.occluders.is_empty() && l.casters.is_empty() && l.lights.is_empty());
        }
    }
}
