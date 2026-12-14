//! The viewport's lighting preview: the visible part of the map drawn by the
//! game's own renderer (`rgx_gfx`) on a GPU device of its own, read back and
//! shown as an egui texture under the editor's overlays. Because the pixels
//! come from the same code as in the game, whatever its lighting pass draws
//! (shadows, shafts, bounce, bloom) looks the same here.
//!
//! Each frame the scene is rebuilt from the document the way the game's
//! scripts would build it: the map's tile layers and its extra layers, the
//! windows a light file draws, events as a new game shows them, the
//! player where there is one, light fixtures, then the lighting command ([`lighting`], which mirrors
//! `crates/runtime/src/prelude/light.rb`). Nothing is rendered again while
//! the scene and the camera stay the same.
//!
//! What the editor cannot know is left out or fixed: the parallax is
//! pinned to the map's top-left corner instead of scrolling; events show
//! the page a new game shows (every switch off, every variable 0, the
//! starting party) and stand where the map puts them; the player is drawn
//! as the starting party's leader, on the map the game starts on or where
//! `--player` puts it; a light's own `switch` counts as on.
//!
//! [`render`] draws the same scene without a window, for `--render`: any
//! area of a map, lit or not, written to a PNG.

use crate::doc::MapDoc;
use crate::lights::{self, Entry, Scene, Source, TILE};
use crate::rpg::{self, Event, Tileset};
use crate::view::Camera;
use crate::viewport::{LoadedMap, Tex, IMAGE_EXTS};
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Shape, TextureHandle, TextureOptions};
use rgx_core::lights::{self as core, Follow, LightDef, LightFile, Occluders, WindowStyle};
use rgx_core::vfs::{Context, Vfs};
use rgx_gfx::render::Renderer;
use rgx_gfx::scene::{Caster, Cmd, Frame, Light, LightKind, Lighting, Quad, Table, TexId, TilemapCmd, Upload};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Output pixels per map pixel are never more than this; closer zooms
/// magnify the image.
const MAX_SCALE: f64 = 2.0;
/// Largest image rendered and read back, in pixels.
const MAX_PIXELS: f64 = 2_500_000.0;
/// Largest side the renderer draws.
const MAX_SIDE: u32 = 8192;
/// Largest side of a window's picture, as in the game.
const MAX_ART: u32 = 1024;
const DEG: f32 = std::f32::consts::PI / 180.0;

// ---- the camera

/// The part of the map one preview image shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Map pixel at the image's top-left corner (fractions allowed).
    pub x: f32,
    pub y: f32,
    /// Size in map pixels, the renderer's logical size.
    pub w: u32,
    pub h: u32,
    /// Size of the image in pixels.
    pub pw: u32,
    pub ph: u32,
    /// Where the image's top-left corner goes on screen, in screen pixels.
    pub sx: f32,
    pub sy: f32,
    /// One image pixel is one screen pixel, or a whole number of them.
    pub crisp: bool,
}

/// One axis of a view covering map pixels `lo..hi` at `s` image pixels per
/// map pixel, where map pixel 0 is at screen pixel `a` and a map pixel is
/// `on_screen` screen pixels: the map pixel it starts at, its logical size,
/// its size in pixels and its screen pixel.
/// With `snap` the start is moved onto a screen pixel and the size chosen
/// so the image is a whole number of pixels long, which keeps image pixels
/// on screen pixels. At a whole scale the map's own pixels are kept on
/// them too (as the game draws them), which may move the picture by up to
/// half a screen pixel.
fn axis(lo: f64, hi: f64, s: f64, a: f64, on_screen: f64, snap: bool) -> (f64, u32, u32, f64) {
    if !snap {
        let w = (hi - lo).ceil().max(1.0);
        return (lo, w as u32, (w * s).round().max(1.0) as u32, a + lo * on_screen);
    }
    let a = if (s - s.round()).abs() < 1e-6 { a.round() } else { a };
    let p0 = (a + lo * s + 1e-4).floor();
    let start = (p0 - a) / s;
    let least = (hi - start).ceil().max(1.0) as u32;
    let mut best = (least, f64::MAX);
    for w in least..least + 64 {
        let p = w as f64 * s;
        let err = (p - p.round()).abs();
        if p.round() >= 1.0 && err < best.1 - 1e-9 {
            best = (w, err);
            if err < 1e-3 {
                break;
            }
        }
    }
    (start, best.0, (best.0 as f64 * s).round().max(1.0) as u32, p0)
}

/// The view for a viewport `rect` (min x, min y, max x, max y in points)
/// whose top-left is `origin`, over a map of `map` pixels, on a screen with
/// `ppp` pixels per point. `None` when no part of the map is visible.
pub fn view_for(cam: &Camera, origin: [f32; 2], rect: [f32; 4], map: [f32; 2], ppp: f32) -> Option<View> {
    let a = cam.screen_to_map(origin, [rect[0], rect[1]]);
    let b = cam.screen_to_map(origin, [rect[2], rect[3]]);
    let (x0, y0) = (a[0].max(0.0) as f64, a[1].max(0.0) as f64);
    let (x1, y1) = (b[0].min(map[0]) as f64, b[1].min(map[1]) as f64);
    if !(x1 > x0 && y1 > y0) || !(cam.zoom > 0.0 && ppp > 0.0) {
        return None;
    }
    let on_screen = cam.zoom as f64 * ppp as f64;
    let mut s = on_screen.min(MAX_SCALE);
    let pixels = (x1 - x0) * s * (y1 - y0) * s;
    let reduced = pixels > MAX_PIXELS;
    if reduced {
        s *= (MAX_PIXELS / pixels).sqrt();
    }
    let exact = !reduced && s == on_screen;
    let a = |i: usize| (origin[i] as f64 + cam.pan[i] as f64) * ppp as f64;
    let (x, w, pw, sx) = axis(x0, x1, s, a(0), on_screen, exact);
    let (y, h, ph, sy) = axis(y0, y1, s, a(1), on_screen, exact);
    if pw > MAX_SIDE || ph > MAX_SIDE {
        return None;
    }
    Some(View { x: x as f32, y: y as f32, w, h, pw, ph, sx: sx as f32, sy: sy as f32, crisp: !reduced })
}

// ---- the lighting command

/// What a map's lighting is built from besides its light file.
pub struct LightScene<'a> {
    pub file: &'a LightFile,
    /// The file's lights and those events add, with their seeds
    /// (`lights::all`).
    pub entries: &'a [Entry],
    /// What `follow` lights attach to.
    pub scene: &'a Scene<'a>,
    /// The game's frame counter.
    pub frame: u64,
    /// Screen position of map pixel (0, 0).
    pub origin: [f32; 2],
    /// The lit area on screen: x, y, w, h.
    pub clip: [f32; 4],
    /// Size of the map in pixels.
    pub map_size: [f32; 2],
    /// Shadow-casting rectangles in map pixels ([`wall_rects`]); used when
    /// some light casts shadows.
    pub occluders: &'a Arc<Vec<[f32; 4]>>,
    /// The parts of them that are wall faces.
    pub faces: &'a Arc<Vec<[f32; 4]>>,
    /// The characters that throw shadows ([`casters`]), their feet in map
    /// pixels.
    pub characters: &'a [Caster],
    /// For each window of the file, the texture of its glass
    /// (`windowart::glow`), or 0 when the engine does not draw it. May be
    /// shorter than the list of windows.
    pub panes: &'a [TexId],
}

/// The renderer's id of a light with this seed; exact in a 32-bit float.
fn light_id(seed: u64) -> u64 {
    seed & 0xff_ffff
}

/// One light of a light file at `frame`, shining from screen pixel `pos`.
pub fn light_of(l: &LightDef, seed: u64, file: &LightFile, frame: u64, pos: [f32; 2]) -> Light {
    let k = if l.flicker > 0.0 { core::flicker(seed, frame, l.flicker) } else { 1.0 };
    let p = if l.pulse > 0.0 { core::pulse(frame, l.pulse, l.pulse_period) } else { 1.0 };
    let mut out = Light {
        id: light_id(seed),
        pos,
        radius: l.radius * TILE * (1.0 - 0.12 * (1.0 - k)),
        color: l.color.map(|c| c as f32 / 255.0),
        intensity: l.intensity * k * p,
        falloff: l.falloff,
        cone: l.cone.map_or([0.0; 3], |c| [c.direction * DEG, c.spread * DEG / 2.0, c.softness * DEG]),
        shadows: l.shadows.unwrap_or(file.shadows),
        size: l.size * TILE,
        kind: LightKind::Point,
        height: l.height * TILE,
        pane: 0,
        pane_width: 0.0,
    };
    if let Some(s) = l.shaft {
        out.radius = l.radius * TILE;
        out.cone = [l.cone.map_or(90.0, |c| c.direction) * DEG, 0.0, 0.0];
        out.kind = LightKind::Shaft {
            half_width: s.width * TILE / 2.0,
            glass: s.glass * TILE,
            rise: s.rise * TILE,
            spread: s.spread,
        };
    }
    out
}

/// The lighting command of a map, as the game's `light.rb` emits it, or
/// `None` when the map is drawn unlit. Every switch counts as on.
pub fn lighting(s: &LightScene) -> Option<Lighting> {
    let f = s.file;
    let ambient = lights::ambient_mult(f);
    // In the game's order: the file's lights, its windows, those events add, the sun.
    let entries = |from_file: bool| {
        s.entries.iter().filter(move |e| matches!(e.source, Source::File(_)) == from_file).filter_map(|e| {
            let p = s.scene.pos(&e.light)?;
            Some(light_of(&e.light, e.seed, f, s.frame, [p[0] + s.origin[0], p[1] + s.origin[1]]))
        })
    };
    let mut out: Vec<Light> = entries(true).collect();
    // Sky light through each window.
    for (i, w) in f.windows.iter().enumerate() {
        let l = w.light(&f.sky);
        if l.intensity <= 0.0 {
            continue;
        }
        let pos = [l.x * TILE + TILE / 2.0 + l.offset[0] + s.origin[0], l.y * TILE + TILE / 2.0 + l.offset[1] + s.origin[1]];
        let mut light = light_of(&l, lights::seed_of(&format!("window:{}", w.id)), f, s.frame, pos);
        // Only the glass of a window the engine draws glows.
        light.pane = s.panes.get(i).copied().unwrap_or(0);
        light.pane_width = w.width * TILE;
        out.push(light);
    }
    out.extend(entries(false));
    // The sun or moon over an outdoor map.
    if f.sky.outdoor && f.sky.intensity > 0.0 {
        out.push(Light {
            id: light_id(lights::seed_of("sky")),
            pos: [0.0, 0.0],
            radius: f.shadow_length * 96.0,
            color: f.sky.color.map(|c| c as f32 / 255.0),
            intensity: f.sky.intensity,
            falloff: 1.0,
            cone: [f.sky.direction * DEG, 0.0, 0.0],
            shadows: f.sky.shadows,
            size: 6.0,
            kind: LightKind::Sun,
            ..Default::default()
        });
    }
    let dark = ambient.iter().any(|&m| m < 0.999);
    if out.is_empty() && f.windows.is_empty() && !f.sky.outdoor && !dark {
        return None;
    }
    let shadowing = out.iter().any(|l| l.shadows);
    let casters = match f.character_shadows && shadowing {
        true => s.characters.iter().map(|c| Caster { feet: [c.feet[0] + s.origin[0], c.feet[1] + s.origin[1]], ..*c }).collect(),
        false => Vec::new(),
    };
    Some(Lighting {
        ambient,
        glow: f.glow,
        shadow_length: f.shadow_length,
        clip: s.clip,
        offset: s.origin,
        map_size: s.map_size,
        occluders: if shadowing { s.occluders.clone() } else { Arc::new(Vec::new()) },
        faces: if shadowing { s.faces.clone() } else { Arc::new(Vec::new()) },
        lights: out,
        casters,
        bounce: f.bounce,
        bloom: f.bloom,
        relief: f.relief,
        contact: f.contact,
        exposure: f.exposure,
        saturation: f.saturation,
        contrast: f.contrast,
        time: s.frame as f32,
        ambience: ambience_of(f),
        fog: fog_of(f),
    })
}

/// The map's fog as the renderer takes it.
pub fn fog_of(f: &rgx_core::lights::LightFile) -> rgx_gfx::scene::Fog {
    let g = &f.fog;
    rgx_gfx::scene::Fog {
        density: g.density,
        color: g.color.map(|c| c as f32 / 255.0),
        scale: g.scale,
        speed: g.speed,
        height: g.height * 32.0,
        glow: g.glow,
    }
}

/// The map's ambience as the renderer takes it, resolved as the game does.
pub fn ambience_of(f: &rgx_core::lights::LightFile) -> rgx_gfx::scene::Ambience {
    use rgx_gfx::scene::{Ambience, MoteKind};
    let a = f.ambience.resolve(&f.sky);
    Ambience {
        wind: a.wind,
        blend_ground: a.blend_ground,
        clouds: a.clouds,
        motes: match a.motes {
            rgx_core::lights::Motes::Pollen => MoteKind::Pollen,
            rgx_core::lights::Motes::Fireflies => MoteKind::Fireflies,
            _ => MoteKind::None,
        },
        water: a.water,
        leaves: a.leaves,
    }
}

/// The player as the preview shows it: the tile it stands on and the
/// character sheet and index it is drawn from.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub at: [f32; 2],
    pub name: String,
    pub index: i32,
}

/// Where a character standing on tile (x, y) is drawn from a `w` x `h`
/// cell, in map pixels (x, y, w, h), as the game places it.
fn stand(x: f32, y: f32, w: f32, h: f32, object: bool) -> [f32; 4] {
    let lift = if object { 0.0 } else { 4.0 };
    [x * TILE + TILE / 2.0 - (w / 2.0).floor(), (y + 1.0) * TILE - h - lift, w, h]
}

/// The characters that throw shadows, as `light.rb`'s `casters` gives
/// them, with the picture each is drawn from; `tex` is left 0. They are the
/// player, if one is drawn, then the events that stand on the floor as
/// characters: the page a new game shows is a cell of a character sheet
/// (not a tile, not an object with a `!` name) with something solid drawn
/// in it (`lights::casts_shadow`), not drawn below characters and not
/// pinned to one picture by direction fix. `sheet` finds a character sheet.
pub fn casters<'a>(events: &[Event], player: Option<&Player>, sheet: impl Fn(&str) -> Option<Pic<'a>>) -> Vec<(Pic<'a>, Caster)> {
    let cast = |id: u64, name: &str, index: i32, direction: i32, pattern: i32, x: f32, y: f32| {
        if name.is_empty() || name.starts_with('!') {
            return None;
        }
        let pic = sheet(name)?;
        let src = rpg::character_cell(name, index, direction, pattern, pic.w, pic.h)?.src;
        let d = stand(x, y, src[2], src[3], false);
        let feet = [x * TILE + TILE / 2.0, d[1] + d[3]];
        core::casts_shadow(pic.pixels, pic.w, src.map(|v| v as u32)).then_some((pic, Caster { id, tex: 0, src, feet, size: [src[2], src[3]] }))
    };
    let mut out: Vec<(Pic<'a>, Caster)> = player.and_then(|p| cast(1, &p.name, p.index, 2, 1, p.at[0], p.at[1])).into_iter().collect();
    out.extend(events.iter().filter_map(|e| {
        let page = e.start_page()?;
        let g = &page.graphic;
        if g.tile_id > 0 || page.priority_type == 0 || page.direction_fix {
            return None;
        }
        cast(1000 + e.id as u64, &g.character_name, g.character_index, g.direction, g.pattern, e.x as f32, e.y as f32)
    }));
    out
}

// ---- occluders

/// The tiles of a map as the game's passage checks see them.
pub struct Tiles<'a> {
    pub map: &'a rpg::Table,
    pub flags: &'a [i16],
    /// Extra layers, bottom to top, each with its tileset's flags.
    pub extra: Vec<(&'a rpg::Table, &'a [i16])>,
    pub events: &'a [Event],
}

fn flag(flags: &[i16], id: i32) -> i16 {
    usize::try_from(id).ok().and_then(|i| flags.get(i)).copied().unwrap_or(0)
}

impl Tiles<'_> {
    /// Tiles at (x, y) with their flags, topmost first: extra layers, then
    /// the map's own three layers.
    fn layered(&self, x: usize, y: usize) -> Vec<(i32, &[i16])> {
        let mut out = Vec::new();
        for (table, flags) in self.extra.iter().rev() {
            for z in (0..3).rev() {
                let id = table.get(x, y, z) as i32;
                if id != 0 {
                    out.push((id, *flags));
                }
            }
        }
        for z in (0..3).rev() {
            out.push((self.map.get(x, y, z) as i32, self.flags));
        }
        out
    }

    /// `Game_Map#passable?` for every direction at once: whether the tile
    /// can be entered from no side.
    fn blocked(&self, x: usize, y: usize) -> bool {
        // Events drawn as tiles under characters count as tiles.
        let mut tiles: Vec<(i32, &[i16])> = self
            .events
            .iter()
            .filter(|e| e.x == x as i32 && e.y == y as i32)
            .filter_map(|e| e.pages.first())
            .filter(|p| p.graphic.tile_id > 0 && p.priority_type == 0 && !p.through)
            .map(|p| (p.graphic.tile_id, self.flags))
            .collect();
        tiles.extend(self.layered(x, y));
        let passable = |bit: i16| {
            for (id, flags) in &tiles {
                let f = flag(flags, *id);
                if f & 0x10 != 0 {
                    continue;
                }
                if f & bit == 0 {
                    return true;
                }
                if f & bit == bit {
                    return false;
                }
            }
            false
        };
        ![1, 2, 4, 8].into_iter().any(passable)
    }

    /// `Game_Map#bush?`.
    fn bush(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else { return false };
        x < self.map.xsize && y < self.map.ysize && self.layered(x, y).iter().any(|(id, flags)| flag(flags, *id) & 0x40 != 0)
    }
}

/// The rectangles that cast shadows, in map pixels, as `light.rb`'s
/// `wall_rects` gives them: wall autotiles (A3 and A4) on the bottom layer,
/// or tiles that cannot be entered, merged. With them, the rectangles of
/// those that are wall faces, which only wall autotiles tell.
pub fn wall_rects(mode: Occluders, t: &Tiles) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    if mode == Occluders::None {
        return (Vec::new(), Vec::new());
    }
    let (w, h) = (t.map.xsize, t.map.ysize);
    let mut cells = vec![false; w * h];
    let mut faces = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let wall = core::wall_face(t.map.get(x, y, 0) as i32);
            cells[y * w + x] = match mode {
                Occluders::Impassable => t.blocked(x, y),
                _ => wall.is_some(),
            };
            faces[y * w + x] = mode != Occluders::Impassable && wall == Some(true);
        }
    }
    let rects = |cells: &[bool]| core::cover_rects(w, h, cells).into_iter().map(|r| r.map(|v| v as f32 * TILE)).collect();
    (rects(&cells), rects(&faces))
}

/// With more than 1024 rectangles, only those within 12 tiles of the view
/// (x, y, w, h in map pixels) are passed on, as in the game.
fn near_view(rects: &Arc<Vec<[f32; 4]>>, view: [f32; 4]) -> Arc<Vec<[f32; 4]>> {
    near(rects, rects.len() > 1024, view)
}

/// `rects`, or with `cull` only those within 12 tiles of the view.
fn near(rects: &Arc<Vec<[f32; 4]>>, cull: bool, view: [f32; 4]) -> Arc<Vec<[f32; 4]>> {
    if !cull {
        return rects.clone();
    }
    let m = 12.0 * TILE;
    let (x0, y0) = (view[0] - m, view[1] - m);
    let (x1, y1) = (x0 + view[2] + 2.0 * m, y0 + view[3] + 2.0 * m);
    Arc::new(rects.iter().filter(|r| r[0] + r[2] >= x0 && r[1] + r[3] >= y0 && r[0] <= x1 && r[1] <= y1).copied().collect())
}

// ---- the scene

/// A picture the renderer can be given: straight RGBA8 and an identity
/// that tells it from every other picture.
#[derive(Clone, Copy)]
pub struct Pic<'a> {
    pub key: u64,
    pub w: u32,
    pub h: u32,
    pub pixels: &'a Arc<Vec<u8>>,
}

/// Where a map's pictures come from.
pub trait Art {
    /// The nine sheets and the flags of a tileset, once it is loaded.
    fn sheets(&self, tileset: usize) -> Option<([Option<Pic<'_>>; 9], &[i16])>;
    /// A character sheet by name.
    fn character(&self, name: &str) -> Option<Pic<'_>>;
    /// The map's parallax image, if it has one.
    fn parallax(&self) -> Option<Pic<'_>>;
}

fn pic(t: &Tex) -> Pic<'_> {
    let key = match t.handle.id() {
        egui::TextureId::Managed(n) => n,
        egui::TextureId::User(n) => n | 1 << 63,
    };
    Pic { key, w: t.size[0] as u32, h: t.size[1] as u32, pixels: &t.pixels }
}

impl Art for LoadedMap {
    fn sheets(&self, tileset: usize) -> Option<([Option<Pic<'_>>; 9], &[i16])> {
        let (sheets, flags) = self.sheets_for(tileset)?;
        Some((std::array::from_fn(|i| sheets[i].as_ref().map(pic)), flags))
    }

    fn character(&self, name: &str) -> Option<Pic<'_>> {
        self.chars.get(name)?.as_ref().map(pic)
    }

    fn parallax(&self) -> Option<Pic<'_>> {
        self.parallax.as_ref().map(pic)
    }
}

/// What is drawn of a map.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The viewport's preview: nothing at all unless the map has lighting.
    Preview,
    /// The map as the game shows it.
    Lit,
    /// The map as drawn: no lighting, no windows or fixtures from the light file.
    Unlit,
}

/// A map to draw.
pub struct Input<'a> {
    id: u32,
    doc: &'a MapDoc,
    art: &'a dyn Art,
    /// Whether the map came with a light file.
    had_file: bool,
    /// Tile the player stands on; without one, lights that follow the
    /// player are left out.
    player: Option<[f32; 2]>,
    /// The player is drawn there (and throws a shadow), as what.
    body: Option<(String, i32)>,
    /// Changes whenever tiles, layers or their tilesets do.
    rev: u64,
    own_hidden: [bool; 3],
    hidden: &'a HashSet<u64>,
    mode: Mode,
}

impl<'a> Input<'a> {
    fn of(lm: &'a LoadedMap) -> Input<'a> {
        Input {
            id: lm.id,
            doc: &lm.doc,
            art: lm,
            had_file: lm.lit.had_file,
            player: Some(lm.lit.player),
            body: rpg::new_game().leader.filter(|_| lm.lit.start_map),
            rev: lm.tiles_rev,
            own_hidden: lm.own_hidden,
            hidden: &lm.hidden,
            mode: Mode::Preview,
        }
    }

    /// Flags of the map's own tileset.
    fn flags(&self) -> &'a [i16] {
        self.art.sheets(self.doc.map.tileset_id).map_or(&[], |s| s.1)
    }
}

/// A tile layer as the renderer takes it.
struct Layer {
    map: Arc<Table>,
    flags: Arc<Table>,
    tileset: usize,
}

/// The renderer's copies of a map's tile tables, rebuilt when tiles change.
struct Tables {
    key: TablesKey,
    own: Layer,
    extra: Vec<Layer>,
    /// Some tile is animated (A1: water).
    animated: bool,
}

#[derive(PartialEq, Clone)]
struct TablesKey {
    map: u32,
    rev: u64,
    own_hidden: [bool; 3],
    /// Which extra layers are shown, with their tilesets.
    extra: Vec<(u64, usize, bool)>,
}

fn flags_table(flags: &[i16]) -> Arc<Table> {
    Arc::new(Table { xsize: flags.len(), ysize: 1, zsize: 1, data: flags.to_vec() })
}

impl Tables {
    fn key(lm: &Input) -> TablesKey {
        TablesKey {
            map: lm.id,
            rev: lm.rev,
            own_hidden: lm.own_hidden,
            extra: lm.doc.extra.iter().map(|l| (l.uid, l.tileset_id, !lm.hidden.contains(&l.uid) && lm.art.sheets(l.tileset_id).is_some())).collect(),
        }
    }

    fn build(lm: &Input, key: TablesKey) -> Tables {
        let m = &lm.doc.map;
        let (w, h) = (m.width, m.height);
        let n = w * h;
        let mut data = vec![0i16; n * 4];
        let len = data.len().min(m.data.data.len());
        data[..len].copy_from_slice(&m.data.data[..len]);
        for (z, _) in lm.own_hidden.iter().enumerate().filter(|(_, hidden)| **hidden) {
            data[z * n..(z + 1) * n].fill(0);
        }
        let mut animated = data[..n * 3].iter().any(|&id| (2048..2816).contains(&id));
        let own = Layer {
            map: Arc::new(Table { xsize: w, ysize: h, zsize: 4, data }),
            flags: flags_table(lm.flags()),
            tileset: m.tileset_id,
        };
        let mut extra = Vec::new();
        for (l, (_, _, shown)) in lm.doc.extra.iter().zip(&key.extra) {
            let Some((_, flags)) = lm.art.sheets(l.tileset_id).filter(|_| *shown) else { continue };
            // Extra layers hold three tile layers; the fourth stays empty.
            let mut data = vec![0i16; n * 4];
            for z in 0..3 {
                for y in 0..h {
                    for x in 0..w {
                        data[x + w * (y + h * z)] = l.data.get(x, y, z);
                    }
                }
            }
            animated |= data.iter().any(|&id| (2048..2816).contains(&id));
            extra.push(Layer {
                map: Arc::new(Table { xsize: w, ysize: h, zsize: 4, data }),
                flags: flags_table(flags),
                tileset: l.tileset_id,
            });
        }
        Tables { key, own, extra, animated }
    }
}

/// The map's shadow-casting rectangles, kept until what they depend on changes.
struct Walls {
    key: (u32, u64, Occluders, Vec<(i32, i32, i32)>),
    rects: Arc<Vec<[f32; 4]>>,
    faces: Arc<Vec<[f32; 4]>>,
}

/// A sprite waiting to be sorted among the others, as the game sorts them:
/// by z, then by the y of its feet, then by creation order.
struct Sprite {
    z: i32,
    y: f32,
    seq: usize,
    quad: Quad,
}

/// How long each part of the last rendered frame took, in milliseconds.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cost {
    /// Building the display list from the document.
    pub build: f32,
    /// Texture uploads and the draw calls.
    pub draw: f32,
    /// Waiting for the GPU and copying the pixels back.
    pub read: f32,
    /// Handing the pixels to egui.
    pub image: f32,
}

enum Gpu {
    Untried,
    Ready(Box<Renderer>),
    Failed,
}

/// What the preview texture currently shows.
struct Shown {
    handle: TextureHandle,
    view: View,
    cmds: Vec<Cmd>,
}

/// The lighting preview's renderer and caches, shared by every map.
pub struct Preview {
    gpu: Gpu,
    next_tex: TexId,
    /// Renderer textures of the editor's images, with when each was last used.
    images: HashMap<u64, (TexId, u64)>,
    /// Renderer textures of window art by style and size.
    art: Vec<((WindowStyle, u32, u32, bool), TexId, u64)>,
    uploads: Vec<Upload>,
    frees: Vec<TexId>,
    /// Counts scenes built, for telling which textures are still in use.
    serial: u64,
    map: u32,
    tables: Option<Tables>,
    walls: Option<Walls>,
    shown: Option<Shown>,
    pub cost: Cost,
    stats: Stats,
}

/// `RGX_PREVIEW_STATS=1` prints the average cost to stderr now and then.
struct Stats {
    on: bool,
    frames: u32,
    sum: Cost,
    since: Option<Instant>,
}

impl Default for Preview {
    fn default() -> Self {
        Preview {
            gpu: Gpu::Untried,
            next_tex: 1,
            images: HashMap::new(),
            art: Vec::new(),
            uploads: Vec::new(),
            frees: Vec::new(),
            serial: 0,
            map: 0,
            tables: None,
            walls: None,
            shown: None,
            cost: Cost::default(),
            stats: Stats { on: std::env::var_os("RGX_PREVIEW_STATS").is_some(), frames: 0, sum: Cost::default(), since: None },
        }
    }
}

fn same_quad(a: &Quad, b: &Quad) -> bool {
    a.tex == b.tex && a.src == b.src && a.pos == b.pos && a.size == b.size && a.clip == b.clip && a.bush == b.bush && a.wrap == b.wrap
}

/// A `w` x `h` image repeated across `clip` (the map's part of the
/// screen), with its top-left corner on the map's, which is at `origin`.
fn parallax_quad(tex: TexId, w: u32, h: u32, origin: [f32; 2], clip: [f32; 4]) -> Quad {
    let mut q = Quad::image(tex, [0.0, 0.0, w as f32, h as f32], clip, clip);
    q.wrap = Some([(clip[0] - origin[0]).rem_euclid(w as f32), (clip[1] - origin[1]).rem_euclid(h as f32)]);
    q
}

fn same_tilemap(a: &TilemapCmd, b: &TilemapCmd) -> bool {
    a.key == b.key
        && a.above == b.above
        && Arc::ptr_eq(&a.map, &b.map)
        && Arc::ptr_eq(&a.flags, &b.flags)
        && a.tex == b.tex
        && (a.ox, a.oy, a.view, a.clip, a.anim) == (b.ox, b.oy, b.view, b.clip, b.anim)
}

/// Whether two display lists built by [`Preview`] draw the same picture.
fn same_cmds(a: &[Cmd], b: &[Cmd]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (Cmd::Quad(a), Cmd::Quad(b)) => same_quad(a, b),
            (Cmd::Tilemap(a), Cmd::Tilemap(b)) => same_tilemap(a, b),
            (Cmd::Lighting(a), Cmd::Lighting(b)) => a == b,
            _ => false,
        })
}

/// Whether anything in the map's lighting moves from frame to frame.
fn animated(f: &LightFile, entries: &[Entry]) -> bool {
    !f.windows.is_empty()
        || entries.iter().any(|e| {
            let l = &e.light;
            l.flicker > 0.0 || l.pulse > 0.0 || l.shaft.is_some() || l.sprite.as_ref().is_some_and(|s| s.animate)
        })
}

/// Source rectangle of a light's fixture on its character sheet, as
/// `light.rb`'s `place_fixture` picks it.
fn fixture_src(name: &str, index: u32, direction: u32, pattern: u32, sheet_w: u32, sheet_h: u32) -> Option<[f32; 4]> {
    let (cw, ch) = if rpg::is_single_character(name) { (sheet_w / 3, sheet_h / 4) } else { (sheet_w / 12, sheet_h / 8) };
    if cw == 0 || ch == 0 {
        return None;
    }
    let row = direction.saturating_sub(2) / 2;
    Some([((index % 4 * 3 + pattern) * cw) as f32, ((index / 4 * 4 + row) * ch) as f32, cw as f32, ch as f32])
}

/// Source rectangle of a tile used as an event's graphic (sheets B to E).
fn tile_src(id: i32) -> [f32; 4] {
    [((id / 128 % 2 * 8 + id % 8) * 32) as f32, (id % 256 / 8 % 16 * 32) as f32, 32.0, 32.0]
}

/// Pixels read back from the renderer as an egui image, without copying
/// when the allocation allows it. The renderer's target is opaque, so
/// straight and premultiplied alpha are the same.
fn into_image(pixels: Vec<u8>, w: u32, h: u32) -> egui::ColorImage {
    let pixels: Vec<Color32> = match bytemuck::allocation::try_cast_vec(pixels) {
        Ok(p) => p,
        Err((_, bytes)) => bytes.chunks_exact(4).map(|c| Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3])).collect(),
    };
    egui::ColorImage { size: [w as usize, h as usize], pixels }
}

impl Preview {
    /// The renderer, created on first use. A failure is logged once.
    fn renderer(&mut self, log: &mut Vec<String>) -> Option<&mut Renderer> {
        if matches!(self.gpu, Gpu::Untried) {
            let made = std::panic::catch_unwind(|| rgx_gfx::render::headless_gpu().map(|(d, q)| Renderer::new(d, q)));
            self.gpu = match made {
                Ok(Ok(r)) => Gpu::Ready(Box::new(r)),
                Ok(Err(e)) => {
                    log.push(format!("Lighting preview unavailable ({e}); the map is shown unlit"));
                    Gpu::Failed
                }
                Err(_) => {
                    log.push("Lighting preview unavailable (the renderer could not start); the map is shown unlit".into());
                    Gpu::Failed
                }
            };
        }
        match &mut self.gpu {
            Gpu::Ready(r) => Some(r),
            _ => None,
        }
    }

    /// The renderer's texture for a picture, uploading it on first use.
    fn image(&mut self, tex: Pic) -> TexId {
        let serial = self.serial;
        if let Some(e) = self.images.get_mut(&tex.key) {
            e.1 = serial;
            return e.0;
        }
        let (w, h) = (tex.w, tex.h);
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || tex.pixels.len() != (w * h * 4) as usize {
            return 0;
        }
        let id = self.next_tex;
        self.next_tex += 1;
        self.uploads.push(Upload { id, width: w, height: h, pixels: tex.pixels.clone(), scale: 1 });
        self.images.insert(tex.key, (id, serial));
        id
    }

    fn sheet_ids(&mut self, sheets: &[Option<Pic>; 9]) -> [TexId; 9] {
        std::array::from_fn(|i| sheets[i].map_or(0, |t| self.image(t)))
    }

    /// The renderer's texture of a window drawn `w` x `h` pixels in `style`,
    /// or with `glow` of its glass alone.
    fn window_art(&mut self, style: WindowStyle, w: u32, h: u32, glow: bool) -> TexId {
        let key = (style, w, h, glow);
        let serial = self.serial;
        if let Some(e) = self.art.iter_mut().find(|e| e.0 == key) {
            e.2 = serial;
            return e.1;
        }
        let id = self.next_tex;
        self.next_tex += 1;
        let art = if glow { rgx_core::windowart::glow } else { rgx_core::windowart::render };
        let pixels = Arc::new(art(style, w, h));
        self.uploads.push(Upload { id, width: w, height: h, pixels, scale: 1 });
        self.art.push((key, id, serial));
        id
    }

    /// Releases renderer textures the scene just built did not use.
    fn drop_unused(&mut self) {
        let serial = self.serial;
        let frees = &mut self.frees;
        self.images.retain(|_, (id, used)| *used == serial || {
            frees.push(*id);
            false
        });
        self.art.retain(|(_, id, used)| *used == serial || {
            frees.push(*id);
            false
        });
    }

    /// The display list for `view` of the map at `frame` (which stands
    /// still in the preview while nothing moves), and whether anything
    /// moves. `None` when the preview has no lighting to show.
    fn build(&mut self, lm: &Input, view: &View, frame: u64) -> Option<(Vec<Cmd>, bool)> {
        let doc = lm.doc;
        // A map without a light file has only the lights its events add,
        // and the game draws those without the file's finishing touches.
        let plain;
        let f = if !lm.had_file && lights::is_empty(&doc.lights) {
            plain = LightFile { bounce: 0.0, bloom: 0.0, relief: 0.0, contact: 0.0, ..LightFile::default() };
            &plain
        } else {
            &doc.lights
        };
        let mut entries = lights::all(doc);
        entries.retain(|e| lm.player.is_some() || e.light.follow != Follow::Player);

        let key = Tables::key(lm);
        if self.tables.as_ref().is_none_or(|t| t.key != key) {
            self.tables = Some(Tables::build(lm, key));
        }
        let moving = animated(f, &entries) || self.tables.as_ref().is_some_and(|t| t.animated);
        let frame = if moving || lm.mode != Mode::Preview { frame } else { 0 };

        let origin = [-view.x, -view.y];
        let (mw, mh) = (doc.map.width as f32 * TILE, doc.map.height as f32 * TILE);
        // Only the map itself is drawn: the tilemap repeats beyond its edges.
        let (cx, cy) = (origin[0].max(0.0), origin[1].max(0.0));
        let clip = [cx, cy, (origin[0] + mw).min(view.w as f32) - cx, (origin[1] + mh).min(view.h as f32) - cy];

        let tiles = Tiles {
            map: &doc.map.data,
            flags: lm.flags(),
            extra: doc.extra.iter().filter_map(|l| Some((&l.data, lm.art.sheets(l.tileset_id)?.1))).collect(),
            events: &doc.map.events,
        };
        let tile_events: Vec<(i32, i32, i32)> = match f.occluders {
            Occluders::Impassable => {
                doc.map.events.iter().filter_map(|e| Some((e.x, e.y, e.start_page()?.graphic.tile_id))).filter(|e| e.2 > 0).collect()
            }
            _ => Vec::new(),
        };
        let walls_key = (lm.id, lm.rev, f.occluders, tile_events);
        if self.walls.as_ref().is_none_or(|w| w.key != walls_key) {
            let (rects, faces) = wall_rects(f.occluders, &tiles);
            self.walls = Some(Walls { rects: Arc::new(rects), faces: Arc::new(faces), key: walls_key });
        }
        let walls = self.walls.as_ref()?;
        let seen = [view.x, view.y, view.w as f32, view.h as f32];
        let occluders = near_view(&walls.rects, seen);
        let faces = near(&walls.faces, walls.rects.len() > 1024, seen);

        let scene = Scene { events: &doc.map.events, player: lm.player.unwrap_or([0.0, 0.0]) };
        let player = lm.player.zip(lm.body.as_ref()).map(|(at, (name, index))| Player { at, name: name.clone(), index: *index });
        let characters: Vec<Caster> = casters(&doc.map.events, player.as_ref(), |name| lm.art.character(name))
            .into_iter()
            .map(|(pic, c)| Caster { tex: self.image(pic), ..c })
            .collect();
        let lit = lm.mode != Mode::Unlit;
        self.serial += 1;
        let side = |tiles: f32| ((tiles * TILE).round().max(1.0) as u32).min(MAX_ART);
        let panes: Vec<TexId> = f
            .windows
            .iter()
            .map(|w| if w.style == WindowStyle::None { 0 } else { self.window_art(w.style, side(w.width), side(w.height), true) })
            .collect();
        let lighting = lighting(&LightScene {
            file: f,
            entries: &entries,
            scene: &scene,
            frame,
            origin,
            clip,
            map_size: [mw, mh],
            occluders: &occluders,
            faces: &faces,
            characters: &characters,
            panes: &panes,
        })
        .filter(|_| lit);
        if lighting.is_none() && lm.mode == Mode::Preview {
            return None;
        }

        let tables = self.tables.take()?;
        let mut cmds = Vec::new();
        let own_sheets = lm.art.sheets(doc.map.tileset_id).map_or([None; 9], |s| s.0);
        let mut layers: Vec<(&Layer, [TexId; 9])> = vec![(&tables.own, self.sheet_ids(&own_sheets))];
        for l in &tables.extra {
            if let Some((sheets, _)) = lm.art.sheets(l.tileset) {
                layers.push((l, self.sheet_ids(&sheets)));
            }
        }
        let tilemaps = |cmds: &mut Vec<Cmd>, above: bool| {
            for (i, (l, tex)) in layers.iter().enumerate() {
                cmds.push(Cmd::Tilemap(TilemapCmd {
                    key: i as u64 + 1,
                    above,
                    map: l.map.clone(),
                    flags: l.flags.clone(),
                    tex: *tex,
                    ox: view.x,
                    oy: view.y,
                    offset: [0.0, 0.0],
                    view: [view.w as f32, view.h as f32],
                    clip,
                    anim: (frame / 30) as u32,
                    tone: [0.0; 4],
                }));
            }
        };
        // The parallax behind everything: repeated over the map from its
        // top-left corner, moving with the tiles.
        if let Some(p) = lm.art.parallax() {
            cmds.push(Cmd::Quad(parallax_quad(self.image(p), p.w, p.h, origin, clip)));
        }
        tilemaps(&mut cmds, false);

        // Events as a new game shows them, then the player, the windows
        // the light file draws (on the walls, under characters in front of
        // them) and the lights' fixtures.
        let mut sprites = Vec::new();
        for (seq, ev) in doc.map.events.iter().enumerate() {
            let Some(page) = ev.start_page() else { continue };
            let g = &page.graphic;
            let z = page.priority_type.clamp(0, 2) as i32 * 100;
            let feet = (ev.y + 1) as f32 * TILE;
            if g.tile_id > 0 {
                let Some(Some(tex)) = usize::try_from(5 + g.tile_id / 256).ok().and_then(|i| own_sheets.get(i)).copied() else { continue };
                let dst = [ev.x as f32 * TILE + origin[0], ev.y as f32 * TILE + origin[1], TILE, TILE];
                let quad = Quad::image(self.image(tex), tile_src(g.tile_id), dst, clip);
                sprites.push(Sprite { z, y: feet, seq, quad });
                continue;
            }
            let Some(tex) = lm.art.character(&g.character_name) else { continue };
            let Some(cell) = rpg::character_cell(&g.character_name, g.character_index, g.direction, g.pattern, tex.w, tex.h) else { continue };
            let d = rpg::character_dst(ev.x, ev.y, cell.src[2], cell.src[3], cell.object);
            let mut quad = Quad::image(self.image(tex), cell.src, [d[0] + origin[0], d[1] + origin[1], d[2], d[3]], clip);
            // Standing in a bush fades the legs.
            if page.priority_type == 1 && !cell.object && tiles.bush(ev.x, ev.y) {
                quad.bush = [8.0, 128.0 / 255.0];
            }
            sprites.push(Sprite { z, y: d[1] + d[3], seq, quad });
        }
        let mut seq = doc.map.events.len();
        if let Some(p) = &player {
            // Facing down, standing still.
            let cell = lm.art.character(&p.name).and_then(|tex| Some((tex, rpg::character_cell(&p.name, p.index, 2, 1, tex.w, tex.h)?)));
            if let Some((tex, cell)) = cell {
                let d = stand(p.at[0], p.at[1], cell.src[2], cell.src[3], cell.object);
                let mut quad = Quad::image(self.image(tex), cell.src, [d[0] + origin[0], d[1] + origin[1], d[2], d[3]], clip);
                if !cell.object && tiles.bush(p.at[0].round() as i32, p.at[1].round() as i32) {
                    quad.bush = [8.0, 128.0 / 255.0];
                }
                seq += 1;
                sprites.push(Sprite { z: 100, y: d[1] + d[3], seq, quad });
            }
        }
        for w in f.windows.iter().filter(|w| lit && w.style != WindowStyle::None) {
            let (pw, ph) = (side(w.width), side(w.height));
            let tex = self.window_art(w.style, pw, ph, false);
            let (x, y) = (w.x * TILE, (w.y - w.height + 1.0) * TILE);
            let dst = [x + origin[0], y + origin[1], pw as f32, ph as f32];
            let quad = Quad::image(tex, [0.0, 0.0, pw as f32, ph as f32], dst, clip);
            seq += 1;
            sprites.push(Sprite { z: 0, y: y + ph as f32, seq, quad });
        }
        for e in entries.iter().filter(|e| lit && matches!(e.source, Source::File(_))) {
            let Some(s) = &e.light.sprite else { continue };
            let (Some(a), Some(tex)) = (scene.anchor(&e.light), lm.art.character(&s.name)) else { continue };
            let pattern = if s.animate { (frame / 12 % 3) as u32 } else { 1 };
            let Some(src) = fixture_src(&s.name, s.index, s.direction, pattern, tex.w, tex.h) else { continue };
            // The cell's bottom centre sits on the bottom centre of the
            // light's tile, whatever the light's offset.
            let feet = a[1] + TILE / 2.0;
            let dst = [a[0] - (src[2] / 2.0).floor() + origin[0], feet - src[3] + origin[1], src[2], src[3]];
            let quad = Quad::image(self.image(tex), src, dst, clip);
            seq += 1;
            sprites.push(Sprite { z: 100, y: feet, seq, quad });
        }
        sprites.sort_by(|a, b| a.z.cmp(&b.z).then(a.y.total_cmp(&b.y)).then(a.seq.cmp(&b.seq)));
        let over = sprites.partition_point(|s| s.z < 200);
        let mut sprites = sprites.into_iter().map(|s| Cmd::Quad(s.quad));
        cmds.extend(sprites.by_ref().take(over));
        tilemaps(&mut cmds, true);
        cmds.extend(sprites);
        cmds.extend(lighting.map(Cmd::Lighting));

        drop(layers);
        self.tables = Some(tables);
        if self.map != lm.id {
            self.map = lm.id;
            self.drop_unused();
        }
        Some((cmds, moving))
    }

    /// Draws the lit map into the viewport `rect`, under whatever the
    /// caller paints next. Returns false when there is nothing to show
    /// this way (no lighting, or no GPU) and the caller should draw the
    /// map itself.
    pub fn show(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        lm: &LoadedMap,
        rect: Rect,
        cam: &Camera,
        origin: Pos2,
        log: &mut Vec<String>,
    ) -> bool {
        if matches!(self.gpu, Gpu::Failed) {
            return false;
        }
        let ctx = ui.ctx();
        let ppp = ctx.pixels_per_point();
        let map = [lm.doc.map.width as f32 * TILE, lm.doc.map.height as f32 * TILE];
        let Some(view) = view_for(cam, [origin.x, origin.y], [rect.min.x, rect.min.y, rect.max.x, rect.max.y], map, ppp) else {
            return false;
        };
        let started = Instant::now();
        let frame = (ui.input(|i| i.time) * 60.0) as u64;
        let Some((cmds, moving)) = self.build(&Input::of(lm), &view, frame) else { return false };
        let build = started.elapsed().as_secs_f32() * 1000.0;

        let fresh = self.uploads.is_empty() && self.shown.as_ref().is_some_and(|s| s.view == view && same_cmds(&s.cmds, &cmds));
        if !fresh {
            let frame = Frame {
                width: view.w,
                height: view.h,
                uploads: std::mem::take(&mut self.uploads),
                frees: std::mem::take(&mut self.frees),
                brightness: 1.0,
                rate: 60,
                ..Default::default()
            };
            let Some(renderer) = self.renderer(log) else { return false };
            let size = (view.pw, view.ph);
            let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let t0 = Instant::now();
                renderer.apply(&frame);
                renderer.draw(&frame, &cmds, size);
                let t1 = Instant::now();
                let pixels = renderer.read_composited(size.0, size.1, None, 1.0);
                (pixels, t1 - t0, t1.elapsed())
            }));
            let (pixels, draw, read) = match rendered {
                Ok(r) if r.0.len() == (size.0 * size.1 * 4) as usize => r,
                _ => {
                    log.push("Lighting preview stopped (the renderer failed); the map is shown unlit".into());
                    self.gpu = Gpu::Failed;
                    self.shown = None;
                    return false;
                }
            };
            let t2 = Instant::now();
            let image = into_image(pixels, size.0, size.1);
            // Whole-pixel magnification keeps the art's hard edges, as the
            // tiles drawn without the preview have; a reduced image is smoothed.
            let options = if view.crisp { TextureOptions::NEAREST } else { TextureOptions::LINEAR };
            let handle = match self.shown.take() {
                Some(mut s) => {
                    s.handle.set(image, options);
                    s.handle
                }
                None => ctx.load_texture("lighting preview", image, options),
            };
            self.shown = Some(Shown { handle, view, cmds });
            self.cost = Cost { build, draw: draw.as_secs_f32() * 1000.0, read: read.as_secs_f32() * 1000.0, image: t2.elapsed().as_secs_f32() * 1000.0 };
            self.count(&view);
        }
        let Some(shown) = &self.shown else { return false };

        // The image on screen, cut to the map (the renderer leaves what is
        // beyond the map's edges black).
        let zoom = cam.zoom;
        let full = Rect::from_min_size(egui::pos2(view.sx / ppp, view.sy / ppp), egui::vec2(view.w as f32 * zoom, view.h as f32 * zoom));
        let m = cam.map_to_screen([origin.x, origin.y], [0.0, 0.0]);
        let map_rect = Rect::from_min_size(egui::pos2(m[0], m[1]), egui::vec2(map[0] * zoom, map[1] * zoom));
        let part = full.intersect(map_rect);
        if part.width() > 0.0 && part.height() > 0.0 {
            let uv = |p: Pos2| egui::pos2((p.x - full.min.x) / full.width(), (p.y - full.min.y) / full.height());
            let mut mesh = Mesh::with_texture(shown.handle.id());
            mesh.add_rect_with_uv(part, Rect::from_min_max(uv(part.min), uv(part.max)), Color32::WHITE);
            painter.add(Shape::mesh(mesh));
        }
        if moving {
            ctx.request_repaint();
        }
        true
    }

    fn count(&mut self, view: &View) {
        let s = &mut self.stats;
        if !s.on {
            return;
        }
        s.frames += 1;
        s.sum.build += self.cost.build;
        s.sum.draw += self.cost.draw;
        s.sum.read += self.cost.read;
        s.sum.image += self.cost.image;
        let since = *s.since.get_or_insert_with(Instant::now);
        if s.frames >= 120 {
            let n = s.frames as f32;
            eprintln!(
                "lighting preview {}x{} px ({}x{} logical): build {:.2} ms, draw {:.2} ms, readback {:.2} ms, image {:.2} ms; {:.1} frames/s",
                view.pw,
                view.ph,
                view.w,
                view.h,
                s.sum.build / n,
                s.sum.draw / n,
                s.sum.read / n,
                s.sum.image / n,
                n / since.elapsed().as_secs_f32().max(1e-6),
            );
            *s = Stats { on: true, frames: 0, sum: Cost::default(), since: None };
        }
    }
}

// ---- rendering a map to a file

/// `--render` and the options that go with it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RenderArgs {
    /// The PNG to write; rendering is asked for when this is set.
    pub out: Option<PathBuf>,
    /// `--area x,y,w,h` in tiles; the whole map without it.
    pub area: Option<[u32; 4]>,
    /// `--scale S`: output pixels per map pixel (1 without it).
    pub scale: Option<f32>,
    /// `--unlit`: the map as drawn, without anything from the light file.
    pub unlit: bool,
    /// `--frame N`: the frame counter flicker and dust are taken at.
    pub frame: u64,
    /// `--lights <file>`: a light file to use instead of the map's own.
    pub lights: Option<PathBuf>,
    /// `--marks`: a labelled tile grid, and marks at lights and windows.
    pub marks: bool,
    /// `--player x,y`: where the player stands; without it, lights that
    /// follow the player are left out.
    pub player: Option<[f32; 2]>,
}

/// Reads `--area x,y,w,h`.
pub fn parse_area(v: &str) -> Option<[u32; 4]> {
    let parts: Vec<u32> = v.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [x, y, w, h] if w > 0 && h > 0 => Some([x, y, w, h]),
        _ => None,
    }
}

/// Reads `--player x,y`.
pub fn parse_point(v: &str) -> Option<[f32; 2]> {
    let (x, y) = v.split_once(',')?;
    let p = [x.trim().parse().ok()?, y.trim().parse().ok()?];
    p.iter().all(|c: &f32| c.is_finite()).then_some(p)
}

/// Rendered images are laid out in blocks of this many tiles, each a whole
/// number of pixels a side, so the pieces of a large image meet exactly.
const BLOCK: u32 = 4;
/// Blocks drawn around each piece and thrown away: light spilling in from
/// what lies beyond its edges (12 tiles, as far as the game looks for
/// occluders off screen).
const MARGIN: u32 = 3;
/// Pixels a side each piece aims at, before its margin.
const PIECE: u32 = 1024;
/// Most blocks a side in a piece: the lighting pass keeps buffers the
/// size of the map area drawn, whatever the scale.
const PIECE_BLOCKS: u32 = 24;
/// Largest image written, in pixels.
const MAX_RENDER: f64 = 16_000_000.0;
const MAX_RENDER_SCALE: f32 = 4.0;

/// How an area of tiles becomes an image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Pixels a side of one block of `BLOCK` tiles.
    pub unit: u32,
    /// Blocks a side drawn at once, before the margin.
    pub piece: u32,
    /// Size of the image.
    pub pw: u32,
    pub ph: u32,
    /// The scale asked for made the image too large and was lowered.
    pub lowered: bool,
}

impl Layout {
    /// Output pixels per map pixel.
    pub fn scale(&self) -> f32 {
        self.unit as f32 / (BLOCK as f32 * TILE)
    }
}

/// The layout for `w` x `h` tiles at about `scale` pixels per map pixel.
pub fn layout(w: u32, h: u32, scale: f32) -> Layout {
    let block = (BLOCK as f32 * TILE) as f64;
    let wanted = (scale.clamp(0.01, MAX_RENDER_SCALE)) as f64;
    let pixels = w as f64 * h as f64 * (TILE as f64 * wanted).powi(2);
    let lowered = pixels > MAX_RENDER;
    let unit = match lowered {
        true => (block * wanted * (MAX_RENDER / pixels).sqrt()).floor(),
        false => (block * wanted).round(),
    }
    .max(1.0) as u32;
    let side = |tiles: u32| ((tiles as u64 * unit as u64 + BLOCK as u64 / 2) / BLOCK as u64).max(1) as u32;
    Layout { unit, piece: (PIECE / unit).clamp(1, PIECE_BLOCKS), pw: side(w), ph: side(h), lowered }
}

/// A picture decoded from a file.
struct Picture {
    key: u64,
    w: u32,
    h: u32,
    pixels: Arc<Vec<u8>>,
}

impl Picture {
    fn pic(&self) -> Pic<'_> {
        Pic { key: self.key, w: self.w, h: self.h, pixels: &self.pixels }
    }
}

/// A map's pictures decoded straight from the file system.
#[derive(Default)]
struct Files {
    sheets: HashMap<usize, ([Option<Picture>; 9], Vec<i16>)>,
    chars: HashMap<String, Option<Picture>>,
    parallax: Option<Picture>,
    count: u64,
}

impl Files {
    fn load(&mut self, vfs: &Vfs, logical: &str, map_id: u32, problems: &mut Vec<String>) -> Option<Picture> {
        let Some(r) = vfs.resolve(logical, IMAGE_EXTS, Context { map_id: Some(map_id) }) else {
            problems.push(format!("image not found: {logical}"));
            return None;
        };
        let decoded = vfs.read(&r).map_err(|e| e.to_string()).and_then(|b| rgx_bitmap::Bitmap::decode(&b));
        match decoded {
            Ok(bmp) if bmp.width() > 0 && bmp.height() > 0 => {
                let (w, h) = (bmp.width(), bmp.height());
                let pixels = bmp.data().get(..(w * h * 4) as usize)?.to_vec();
                self.count += 1;
                Some(Picture { key: self.count, w, h, pixels: Arc::new(pixels) })
            }
            Ok(_) => None,
            Err(e) => {
                problems.push(format!("{}: {e}", r.path));
                None
            }
        }
    }

    fn add_tileset(&mut self, vfs: &Vfs, id: usize, ts: Option<&Tileset>, map_id: u32, problems: &mut Vec<String>) {
        if self.sheets.contains_key(&id) {
            return;
        }
        let Some(ts) = ts else {
            problems.push(format!("tileset {id} not found"));
            return;
        };
        let mut sheets: [Option<Picture>; 9] = Default::default();
        for (slot, name) in sheets.iter_mut().zip(&ts.sheet_names) {
            if !name.is_empty() {
                *slot = self.load(vfs, &format!("Graphics/Tilesets/{name}"), map_id, problems);
            }
        }
        self.sheets.insert(id, (sheets, ts.flags.clone()));
    }

    fn add_character(&mut self, vfs: &Vfs, name: &str, map_id: u32, problems: &mut Vec<String>) {
        if !name.is_empty() && !self.chars.contains_key(name) {
            let p = self.load(vfs, &format!("Graphics/Characters/{name}"), map_id, problems);
            self.chars.insert(name.to_string(), p);
        }
    }
}

impl Art for Files {
    fn sheets(&self, tileset: usize) -> Option<([Option<Pic<'_>>; 9], &[i16])> {
        let (sheets, flags) = self.sheets.get(&tileset)?;
        Some((std::array::from_fn(|i| sheets[i].as_ref().map(Picture::pic)), flags))
    }

    fn character(&self, name: &str) -> Option<Pic<'_>> {
        self.chars.get(name)?.as_ref().map(Picture::pic)
    }

    fn parallax(&self) -> Option<Pic<'_>> {
        self.parallax.as_ref().map(Picture::pic)
    }
}

/// An RGBA8 image being drawn on.
struct Canvas {
    w: u32,
    h: u32,
    data: Vec<u8>,
}

/// Digits 0 to 9, three pixels wide and five tall, a row per three bits.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_001_001_001,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

impl Canvas {
    /// Blends `color` (RGB and opacity) over the rectangle x, y, w, h,
    /// cut to the image.
    fn fill(&mut self, x: i64, y: i64, w: i64, h: i64, color: [u8; 4]) {
        let a = color[3] as u32;
        for py in y.max(0)..(y + h).min(self.h as i64) {
            for px in x.max(0)..(x + w).min(self.w as i64) {
                let i = (py as usize * self.w as usize + px as usize) * 4;
                for c in 0..3 {
                    let old = self.data[i + c] as u32;
                    self.data[i + c] = ((old * (255 - a) + color[c] as u32 * a + 127) / 255) as u8;
                }
            }
        }
    }

    /// The outline of a rectangle, `t` pixels thick.
    fn outline(&mut self, x: i64, y: i64, w: i64, h: i64, t: i64, color: [u8; 4]) {
        self.fill(x, y, w, t, color);
        self.fill(x, y + h - t, w, t, color);
        self.fill(x, y + t, t, h - 2 * t, color);
        self.fill(x + w - t, y + t, t, h - 2 * t, color);
    }

    /// A number on a dark plate with its top-left corner at (x, y), each
    /// digit pixel `k` pixels a side.
    fn number(&mut self, x: i64, y: i64, n: u32, k: i64, color: [u8; 4]) {
        let text = n.to_string();
        self.fill(x, y, text.len() as i64 * 4 * k + k, 7 * k, [0, 0, 0, 200]);
        for (i, d) in text.bytes().enumerate() {
            let bits = DIGITS[(d - b'0') as usize];
            for row in 0..5 {
                for col in 0..3 {
                    if bits >> (14 - row * 3 - col) & 1 == 1 {
                        self.fill(x + k + (i as i64 * 4 + col) * k, y + k + row * k, k, k, color);
                    }
                }
            }
        }
    }
}

/// Tiles between grid lines so that their labels fit: 5, or more at small scales.
fn grid_step(tile_px: f32) -> u32 {
    [5, 10, 20, 50, 100, 200].into_iter().find(|s| *s as f32 * tile_px >= 40.0).unwrap_or(500)
}

/// Draws the `--marks` overlay on an image of `area` (x, y, w, h in tiles)
/// at `scale` pixels per map pixel: a grid with tile coordinates along the
/// top and left edges, a cross at each light (map pixels) and a rectangle
/// around each window (x, y, w, h in map pixels).
fn draw_marks(c: &mut Canvas, area: [u32; 4], scale: f32, lights: &[[f32; 2]], windows: &[[f32; 4]]) {
    const GRID: [u8; 4] = [255, 230, 60, 110];
    const SHADE: [u8; 4] = [0, 0, 0, 70];
    const LABEL: [u8; 4] = [255, 235, 90, 255];
    const LIGHT: [u8; 4] = [80, 240, 255, 255];
    const WINDOW: [u8; 4] = [255, 110, 230, 255];
    const EDGE: [u8; 4] = [0, 0, 0, 255];
    let tile = TILE * scale;
    let step = grid_step(tile);
    let k = if c.w.min(c.h) >= 480 { 2 } else { 1 };
    let px = |map: f32, first: u32| ((map - first as f32 * TILE) * scale).round() as i64;
    let lines = |first: u32, count: u32| (first.div_ceil(step) * step..=first + count).step_by(step as usize);
    // A light line with a dark one beside it shows on any ground.
    for t in lines(area[0], area[2]) {
        c.fill(px(t as f32 * TILE, area[0]), 0, 1, c.h as i64, GRID);
        c.fill(px(t as f32 * TILE, area[0]) + 1, 0, 1, c.h as i64, SHADE);
    }
    for t in lines(area[1], area[3]) {
        c.fill(0, px(t as f32 * TILE, area[1]), c.w as i64, 1, GRID);
        c.fill(0, px(t as f32 * TILE, area[1]) + 1, c.w as i64, 1, SHADE);
    }
    for w in windows {
        let (x, y) = (px(w[0], area[0]), px(w[1], area[1]));
        let (w, h) = (((w[2] * scale).round() as i64).max(3), ((w[3] * scale).round() as i64).max(3));
        c.outline(x - 1, y - 1, w + 2, h + 2, 3, EDGE);
        c.outline(x, y, w, h, 1, WINDOW);
    }
    for l in lights {
        let (x, y) = (px(l[0], area[0]), px(l[1], area[1]));
        let r = 3 * k + 1;
        c.fill(x - r - 1, y - 1, 2 * r + 3, 3, EDGE);
        c.fill(x - 1, y - r - 1, 3, 2 * r + 3, EDGE);
        c.fill(x - r, y, 2 * r + 1, 1, LIGHT);
        c.fill(x, y - r, 1, 2 * r + 1, LIGHT);
    }
    // Labels last, so nothing covers them: columns along the top, rows
    // down the left.
    for t in lines(area[0], area[2]) {
        c.number(px(t as f32 * TILE, area[0]) + 2, 0, t, k, LABEL);
    }
    for t in lines(area[1], area[3]) {
        c.number(0, px(t as f32 * TILE, area[1]) + 2, t, k, LABEL);
    }
}

/// Renders a map to a PNG without a window, as `--render` asks: the same
/// scene as the viewport's preview, drawn by the game's renderer in pieces
/// that are stitched together. `tilesets` holds the tilesets the map and
/// its extra layers use; `had_file` says whether `doc` came with a light
/// file. Returns the line to print, and what went wrong on the way.
pub fn render(
    vfs: &Vfs,
    mut doc: MapDoc,
    mut had_file: bool,
    tilesets: &[(usize, Option<Tileset>)],
    args: &RenderArgs,
) -> Result<(String, Vec<String>), String> {
    let started = Instant::now();
    let out = args.out.as_ref().ok_or("no output file")?;
    let mut problems = Vec::new();
    if let Some(path) = &args.lights {
        let text = std::fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let (file, notes) = core::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        problems.extend(notes.into_iter().map(|n| format!("{}: {n}", path.display())));
        doc.load_lights(file);
        had_file = true;
    }
    let (mw, mh) = (doc.map.width as u32, doc.map.height as u32);
    let area = args.area.unwrap_or([0, 0, mw, mh]);
    if area[0] >= mw || area[1] >= mh {
        return Err(format!("area {},{} is outside the {mw}x{mh} map", area[0], area[1]));
    }
    let area = [area[0], area[1], area[2].min(mw - area[0]), area[3].min(mh - area[1])];
    let wanted = args.scale.unwrap_or(1.0);
    if !(wanted.is_finite() && wanted > 0.0) {
        return Err(format!("bad scale {wanted}"));
    }
    let lay = layout(area[2], area[3], wanted);

    let mut files = Files::default();
    for (id, ts) in tilesets {
        files.add_tileset(vfs, *id, ts.as_ref(), doc.id, &mut problems);
    }
    let fixtures = doc.lights.lights.iter().filter_map(|l| Some(l.sprite.as_ref()?.name.clone()));
    // `--player` draws the party's leader there.
    let body = rpg::new_game().leader.filter(|_| args.player.is_some());
    let shown = doc.map.events.iter().filter_map(|e| Some(e.start_page()?.graphic.character_name.clone()));
    let names: Vec<String> = shown.chain(fixtures).chain(body.iter().map(|b| b.0.clone())).collect();
    for name in &names {
        files.add_character(vfs, name, doc.id, &mut problems);
    }
    if !doc.map.parallax_name.is_empty() {
        files.parallax = files.load(vfs, &format!("Graphics/Parallaxes/{}", doc.map.parallax_name), doc.id, &mut problems);
    }

    let hidden = HashSet::new();
    let input = Input {
        id: doc.id,
        doc: &doc,
        art: &files,
        had_file,
        player: args.player,
        body,
        rev: 0,
        own_hidden: [false; 3],
        hidden: &hidden,
        mode: if args.unlit { Mode::Unlit } else { Mode::Lit },
    };
    let mut preview = Preview::default();
    let mut log = Vec::new();
    if preview.renderer(&mut log).is_none() {
        return Err(log.pop().unwrap_or_else(|| "no renderer".into()));
    }
    let mut canvas = Canvas { w: lay.pw, h: lay.ph, data: vec![0; lay.pw as usize * lay.ph as usize * 4] };
    let block = BLOCK as f32 * TILE;
    let blocks = |tiles: u32| tiles.div_ceil(BLOCK);
    let mut pieces = 0;
    for by in (0..blocks(area[3])).step_by(lay.piece as usize) {
        for bx in (0..blocks(area[2])).step_by(lay.piece as usize) {
            // This piece's blocks, with the margin on every side.
            let across = lay.piece.min(blocks(area[2]) - bx) + 2 * MARGIN;
            let down = lay.piece.min(blocks(area[3]) - by) + 2 * MARGIN;
            let view = View {
                x: area[0] as f32 * TILE + (bx as f32 - MARGIN as f32) * block,
                y: area[1] as f32 * TILE + (by as f32 - MARGIN as f32) * block,
                w: across * block as u32,
                h: down * block as u32,
                pw: across * lay.unit,
                ph: down * lay.unit,
                sx: 0.0,
                sy: 0.0,
                crisp: true,
            };
            if view.pw > MAX_SIDE || view.ph > MAX_SIDE {
                return Err(format!("a {}x{} piece is too large to draw", view.pw, view.ph));
            }
            let (cmds, _) = preview.build(&input, &view, args.frame).ok_or("nothing to draw")?;
            let frame = Frame {
                width: view.w,
                height: view.h,
                uploads: std::mem::take(&mut preview.uploads),
                frees: std::mem::take(&mut preview.frees),
                brightness: 1.0,
                rate: 60,
                ..Default::default()
            };
            let renderer = preview.renderer(&mut log).ok_or("no renderer")?;
            let pixels = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                renderer.apply(&frame);
                renderer.draw(&frame, &cmds, (view.pw, view.ph));
                renderer.read_composited(view.pw, view.ph, None, 1.0)
            }))
            .map_err(|_| "the renderer failed")?;
            if pixels.len() != view.pw as usize * view.ph as usize * 4 {
                return Err("the renderer returned no image".into());
            }
            // Keep the middle: what lies inside the margin.
            let (left, top, inset) = (bx * lay.unit, by * lay.unit, MARGIN * lay.unit);
            let cols = (view.pw - 2 * inset).min(lay.pw.saturating_sub(left)) as usize;
            let rows = (view.ph - 2 * inset).min(lay.ph.saturating_sub(top));
            for row in 0..rows {
                let from = ((row + inset) as usize * view.pw as usize + inset as usize) * 4;
                let to = ((row + top) as usize * lay.pw as usize + left as usize) * 4;
                canvas.data[to..to + cols * 4].copy_from_slice(&pixels[from..from + cols * 4]);
            }
            pieces += 1;
        }
    }

    if args.marks {
        let scene = Scene { events: &doc.map.events, player: args.player.unwrap_or([0.0, 0.0]) };
        let lights: Vec<[f32; 2]> = lights::all(&doc)
            .iter()
            .filter(|e| args.player.is_some() || e.light.follow != Follow::Player)
            .filter_map(|e| scene.pos(&e.light))
            .collect();
        let windows: Vec<[f32; 4]> =
            doc.lights.windows.iter().map(|w| [w.x * TILE, (w.y - w.height + 1.0) * TILE, w.width * TILE, w.height * TILE]).collect();
        draw_marks(&mut canvas, area, lay.scale(), &lights, &windows);
    }
    image::save_buffer(out, &canvas.data, canvas.w, canvas.h, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("could not write {}: {e}", out.display()))?;
    let lowered = if lay.lowered { format!(" (lowered from {wanted}x to fit {} MP)", MAX_RENDER / 1e6) } else { String::new() };
    let line = format!(
        "rendered map {:03} area {},{},{},{} at {}x{lowered} -> {}x{} ({pieces} piece(s), {:.2} s)",
        doc.id,
        area[0],
        area[1],
        area[2],
        area[3],
        (lay.scale() * 1000.0).round() / 1000.0,
        lay.pw,
        lay.ph,
        started.elapsed().as_secs_f32(),
    );
    Ok((line, problems))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpg::{Graphic, Page};
    use rgx_core::lights::{Cone, Follow, Shaft, WindowDef};

    fn entry(l: LightDef) -> Entry {
        let seed = lights::seed_of(&format!("file:{}", l.id));
        Entry { source: Source::File(0), light: l, seed }
    }

    fn event(id: u32, x: i32, y: i32, name: &str, tile: i32) -> Event {
        let graphic = Graphic { tile_id: tile, character_name: name.into(), ..Default::default() };
        Event { id, name: String::new(), x, y, pages: vec![Page { graphic, priority_type: if tile > 0 { 0 } else { 1 }, ..Default::default() }] }
    }

    /// A 96x128 single-character sheet named `$solid` with every cell
    /// opaque, and one named `$stain` with every cell half transparent.
    fn sheet(name: &str) -> Option<Pic<'static>> {
        static SOLID: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
        static STAIN: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
        let pixels = match name {
            "$solid" => SOLID.get_or_init(|| Arc::new(vec![255; 96 * 128 * 4])),
            "$stain" => STAIN.get_or_init(|| Arc::new(vec![120; 96 * 128 * 4])),
            _ => return None,
        };
        Some(Pic { key: 1, w: 96, h: 128, pixels })
    }

    fn lit(file: &LightFile, entries: &[Entry], events: &[Event], frame: u64, origin: [f32; 2]) -> Option<Lighting> {
        let scene = Scene { events, player: [2.0, 3.0] };
        let player = Player { at: scene.player, name: "$solid".into(), index: 0 };
        let characters: Vec<Caster> = casters(events, Some(&player), sheet).into_iter().map(|(pic, c)| Caster { tex: pic.key as u32, ..c }).collect();
        let occluders = Arc::new(vec![[32.0, 0.0, 64.0, 64.0]]);
        let faces = Arc::new(vec![[32.0, 32.0, 64.0, 32.0]]);
        let scene = LightScene { file, entries, scene: &scene, frame, origin, clip: [0.0, 0.0, 640.0, 480.0], map_size: [800.0, 600.0], occluders: &occluders, faces: &faces, characters: &characters, panes: &[] };
        lighting(&scene)
    }

    #[test]
    fn an_empty_light_file_draws_no_lighting() {
        assert_eq!(lit(&LightFile::default(), &[], &[], 0, [0.0, 0.0]), None);
        // Darkness alone is enough.
        let dark = LightFile { ambient: [40, 48, 72], darkness: 0.75, ..Default::default() };
        let l = lit(&dark, &[], &[], 7, [0.0, 0.0]).unwrap();
        assert!((l.ambient[0] - (0.25 + 0.75 * 40.0 / 255.0)).abs() < 1e-6);
        assert!(l.lights.is_empty() && l.occluders.is_empty() && l.casters.is_empty());
        assert_eq!(l.time, 7.0);
        // So is a window, or the open sky.
        let mut windowed = LightFile::default();
        windowed.windows.push(WindowDef { id: "w".into(), ..Default::default() });
        assert!(lit(&windowed, &[], &[], 0, [0.0, 0.0]).is_some());
        let mut outdoor = LightFile::default();
        outdoor.sky.outdoor = true;
        assert!(lit(&outdoor, &[], &[], 0, [0.0, 0.0]).is_some());
    }

    #[test]
    fn settings_pass_straight_through() {
        let f = LightFile {
            glow: 0.2,
            shadow_length: 0.8,
            bounce: 0.6,
            bloom: 0.1,
            relief: 0.4,
            contact: 0.5,
            exposure: 1.2,
            saturation: 0.9,
            contrast: 1.1,
            darkness: 1.0,
            ambient: [0, 0, 0],
            ..Default::default()
        };
        let l = lit(&f, &[], &[], 0, [3.0, 4.0]).unwrap();
        assert_eq!(
            (l.glow, l.shadow_length, l.bounce, l.bloom, l.relief, l.contact, l.exposure, l.saturation, l.contrast),
            (0.2, 0.8, 0.6, 0.1, 0.4, 0.5, 1.2, 0.9, 1.1)
        );
        assert_eq!(l.ambient, [0.0; 3]);
        assert_eq!(l.offset, [3.0, 4.0]);
        assert_eq!(l.clip, [0.0, 0.0, 640.0, 480.0]);
    }

    #[test]
    fn point_lights_follow_the_game() {
        let def = LightDef {
            id: "torch".into(),
            x: 12.0,
            y: 8.0,
            radius: 4.5,
            color: [255, 128, 0],
            intensity: 0.9,
            falloff: 1.5,
            flicker: 0.3,
            cone: Some(Cone { direction: 90.0, spread: 70.0, softness: 20.0 }),
            size: 0.25,
            offset: [2.0, -8.0],
            height: 1.5,
            ..Default::default()
        };
        let file = LightFile { shadows: true, ..Default::default() };
        let e = entry(def.clone());
        let got = lit(&file, &[e.clone()], &[], 123, [-100.0, 10.0]).unwrap();
        let l = got.lights[0];
        // The tile's centre, the offset, then the view.
        assert_eq!(l.pos, [12.0 * 32.0 + 16.0 + 2.0 - 100.0, 8.0 * 32.0 + 16.0 - 8.0 + 10.0]);
        let k = core::flicker(e.seed, 123, 0.3);
        assert!(k < 1.0);
        assert!((l.intensity - 0.9 * k).abs() < 1e-6);
        assert!((l.radius - 4.5 * 32.0 * (1.0 - 0.12 * (1.0 - k))).abs() < 1e-4);
        assert_eq!(l.color, [1.0, 128.0 / 255.0, 0.0]);
        assert_eq!(l.falloff, 1.5);
        assert!((l.cone[0] - 90.0 * DEG).abs() < 1e-6 && (l.cone[1] - 35.0 * DEG).abs() < 1e-6 && (l.cone[2] - 20.0 * DEG).abs() < 1e-6);
        assert!(l.shadows, "the file's default applies");
        assert_eq!(l.size, 8.0);
        assert_eq!(l.height, 48.0);
        assert_eq!(l.kind, LightKind::Point);
        assert_eq!(l.id, e.seed & 0xff_ffff);
        // It agrees with what the gizmos and the old preview compute.
        let old = lights::animate(&def, e.seed, 123, [0.0, 0.0]);
        assert_eq!((l.intensity, l.radius), (old.intensity, old.radius));
        // The same frame always looks the same; shadows bring the occluders and casters.
        assert_eq!(lit(&file, &[e.clone()], &[], 123, [-100.0, 10.0]), Some(got.clone()));
        assert_eq!(got.occluders.len(), 1);
        assert_eq!(got.faces.len(), 1);
        assert_eq!(got.map_size, [800.0, 600.0]);
        // The player: a 32x32 cell (facing down, standing) with its feet
        // four pixels above the bottom of its tile.
        let player = Caster { id: 1, tex: 1, src: [32.0, 0.0, 32.0, 32.0], feet: [2.0 * 32.0 + 16.0 - 100.0, 4.0 * 32.0 - 4.0 + 10.0], size: [32.0, 32.0] };
        assert_eq!(got.casters, vec![player]);
        // A light that says otherwise overrides the file.
        let quiet = entry(LightDef { shadows: Some(false), ..def });
        let got = lit(&file, &[quiet], &[], 123, [0.0, 0.0]).unwrap();
        assert!(!got.lights[0].shadows && got.occluders.is_empty() && got.faces.is_empty() && got.casters.is_empty());
    }

    #[test]
    fn pulse_scales_intensity_only() {
        let def = LightDef { id: "p".into(), pulse: 0.5, pulse_period: 100.0, ..Default::default() };
        let l = lit(&LightFile::default(), &[entry(def)], &[], 25, [0.0, 0.0]).unwrap().lights[0];
        assert!((l.intensity - 1.5).abs() < 1e-5);
        assert_eq!(l.radius, 96.0);
    }

    #[test]
    fn shafts_keep_their_length_and_carry_their_shape() {
        let def = LightDef {
            id: "beam".into(),
            x: 5.0,
            y: 6.0,
            radius: 4.0,
            flicker: 0.5,
            shaft: Some(Shaft { width: 1.5, glass: 2.0, rise: 1.0, spread: 0.1 }),
            ..Default::default()
        };
        let l = lit(&LightFile::default(), &[entry(def.clone())], &[], 31, [0.0, 0.0]).unwrap().lights[0];
        assert_eq!(l.radius, 128.0, "no flicker shrink");
        assert!(l.intensity < 1.0, "flicker still dims it");
        assert_eq!(l.cone, [90.0 * DEG, 0.0, 0.0], "straight down unless a direction is given");
        assert_eq!(l.kind, LightKind::Shaft { half_width: 24.0, glass: 64.0, rise: 32.0, spread: 0.1 });
        let aimed = LightDef { cone: Some(Cone { direction: 120.0, spread: 60.0, softness: 15.0 }), ..def };
        let l = lit(&LightFile::default(), &[entry(aimed)], &[], 0, [0.0, 0.0]).unwrap().lights[0];
        assert_eq!(l.cone, [120.0 * DEG, 0.0, 0.0]);
    }

    #[test]
    fn windows_and_the_sky_become_lights() {
        let mut f = LightFile::default();
        f.sky.color = [200, 220, 255];
        f.sky.intensity = 0.8;
        f.sky.direction = 100.0;
        f.windows.push(WindowDef { id: "east".into(), x: 7.0, y: 2.0, width: 2.0, height: 2.0, drop: 1.0, length: 6.0, ..Default::default() });
        f.windows.push(WindowDef { id: "shut".into(), intensity: 0.0, ..Default::default() });
        let got = lit(&f, &[], &[], 0, [10.0, 20.0]).unwrap();
        assert_eq!(got.lights.len(), 1, "a window letting no light in is skipped");
        let l = got.lights[0];
        // The sill: the window's middle column, the bottom of the wall below it.
        assert_eq!(l.pos, [7.5 * 32.0 + 16.0 + 10.0, 3.5 * 32.0 + 16.0 + 20.0]);
        assert_eq!(l.radius, 6.0 * 32.0);
        assert_eq!(l.color, [200.0 / 255.0, 220.0 / 255.0, 1.0]);
        assert!((l.intensity - 0.8).abs() < 1e-6);
        assert!((l.cone[0] - 100.0 * DEG).abs() < 1e-6);
        assert_eq!(l.id, lights::seed_of("window:east") & 0xff_ffff);
        assert_eq!(l.height, 96.0);
        let LightKind::Shaft { half_width, glass, rise, spread } = l.kind else { panic!("not a shaft") };
        assert_eq!((half_width, glass, rise, spread), (2.0 * 0.75 * 16.0, 64.0, 32.0, 0.12));

        // Outdoors the sky itself is one more light, last.
        f.sky.outdoor = true;
        f.shadow_length = 0.5;
        let got = lit(&f, &[], &[], 0, [0.0, 0.0]).unwrap();
        let sun = got.lights[1];
        assert_eq!(sun.kind, LightKind::Sun);
        assert_eq!((sun.radius, sun.size, sun.intensity), (48.0, 6.0, 0.8));
        assert!((sun.cone[0] - 100.0 * DEG).abs() < 1e-6);
        assert!(sun.shadows);
        assert_eq!(sun.id, lights::seed_of("sky") & 0xff_ffff);
        assert_eq!(got.occluders.len(), 1, "the sun casts shadows");
        f.sky.intensity = 0.0;
        assert!(lit(&f, &[], &[], 0, [0.0, 0.0]).unwrap().lights.is_empty());
    }

    #[test]
    fn follow_lights_sit_on_what_they_follow() {
        // Solid figures that still throw no shadow: one drawn below
        // characters, one pinned to a single picture, one a new game does
        // not show yet, and one whose page for a new game is an object.
        let mut under = event(11, 7, 7, "$solid", 0);
        under.pages[0].priority_type = 0;
        let mut pinned = event(12, 8, 8, "$solid", 0);
        pinned.pages[0].direction_fix = true;
        let mut later = event(13, 9, 9, "$solid", 0);
        later.pages[0].locked = true;
        let mut second = event(14, 10, 10, "$solid", 0);
        second.pages.push(event(14, 0, 0, "!Flame", 0).pages.remove(0));
        second.pages.push(Page { locked: true, ..second.pages[0].clone() });
        let events = [
            event(5, 4, 9, "$solid", 0),
            event(6, 1, 1, "!Flame", 0),
            event(7, 2, 2, "", 40),
            event(8, 3, 3, "$stain", 0),
            event(9, 5, 5, "Missing", 0),
            event(10, 6, 6, "", 0),
            under,
            pinned,
            later,
            second,
        ];
        assert_eq!(fixture_src("!Flame", 5, 6, 2, 384, 256), Some([160.0, 192.0, 32.0, 32.0]));
        assert_eq!(fixture_src("!$Torch", 0, 2, 1, 96, 192), Some([32.0, 0.0, 32.0, 48.0]));
        let on_event = entry(LightDef { id: "a".into(), follow: Follow::Event(5), offset: [0.0, -8.0], shadows: Some(true), ..Default::default() });
        let on_player = entry(LightDef { id: "b".into(), follow: Follow::Player, ..Default::default() });
        let gone = entry(LightDef { id: "c".into(), follow: Follow::Event(99), ..Default::default() });
        let got = lit(&LightFile::default(), &[on_event, on_player, gone], &events, 0, [0.0, 0.0]).unwrap();
        assert_eq!(got.lights.len(), 2, "a light following a missing event is dropped");
        assert_eq!(got.lights[0].pos, [4.0 * 32.0 + 16.0, 9.0 * 32.0 + 16.0 - 8.0]);
        assert_eq!(got.lights[1].pos, [2.0 * 32.0 + 16.0, 3.0 * 32.0 + 16.0]);
        // Solid figures throw shadows; objects, tiles, stains painted in
        // translucent pixels, missing sheets and events without a graphic
        // do not. The player comes first.
        let feet: Vec<(u64, [f32; 2])> = got.casters.iter().map(|c| (c.id, c.feet)).collect();
        assert_eq!(feet, vec![(1, [2.0 * 32.0 + 16.0, 4.0 * 32.0 - 4.0]), (1005, [4.0 * 32.0 + 16.0, 10.0 * 32.0 - 4.0])]);
        let off = LightFile { character_shadows: false, ..Default::default() };
        let e = entry(LightDef { id: "a".into(), shadows: Some(true), ..Default::default() });
        assert!(lit(&off, &[e], &events, 0, [0.0, 0.0]).unwrap().casters.is_empty());
    }

    fn table(w: usize, h: usize, z: usize) -> rpg::Table {
        rpg::Table { xsize: w, ysize: h, zsize: z, data: vec![0; w * h * z] }
    }

    #[test]
    fn walls_are_the_wall_autotiles_of_the_bottom_layer() {
        let mut map = table(4, 3, 4);
        // A3 and A4 on layer 0 cast shadows; the same ids higher up do not.
        map.set(0, 0, 0, 4352);
        map.set(1, 0, 0, 8191);
        map.set(3, 2, 0, 2048);
        map.set(2, 2, 1, 5000);
        let t = Tiles { map: &map, flags: &[], extra: Vec::new(), events: &[] };
        // The first is a roof, the second a wall face.
        assert_eq!(wall_rects(Occluders::Walls, &t), (vec![[0.0, 0.0, 64.0, 32.0]], vec![[32.0, 0.0, 32.0, 32.0]]));
        assert_eq!(wall_rects(Occluders::None, &t), (vec![], vec![]));
    }

    #[test]
    fn impassable_tiles_follow_the_passage_rules() {
        // Flags: 1 is open, 2 blocked on every side, 3 a star tile that is
        // blocked (ignored), 4 blocked from one side only.
        let mut flags = vec![0i16; 16];
        flags[0] = 0x10;
        flags[2] = 0x0f;
        flags[3] = 0x1f;
        flags[4] = 0x01;
        let mut map = table(5, 1, 4);
        map.set(0, 0, 0, 1);
        map.set(1, 0, 0, 2);
        map.set(2, 0, 0, 1);
        map.set(2, 0, 2, 3);
        map.set(3, 0, 0, 4);
        // Column 4 is empty: only star tiles, so nothing lets anyone in.
        let t = Tiles { map: &map, flags: &flags, extra: Vec::new(), events: &[] };
        assert_eq!(wall_rects(Occluders::Impassable, &t), (vec![[32.0, 0.0, 32.0, 32.0], [128.0, 0.0, 32.0, 32.0]], vec![]));
        // The topmost tile that is not a star decides: an open tile over the
        // wall opens it, an extra layer's wall closes open ground, and so
        // does an event drawn as a blocked tile.
        map.set(1, 0, 1, 1);
        let mut extra = table(5, 1, 3);
        extra.set(0, 0, 0, 2);
        let events = [event(1, 2, 0, "", 2)];
        let t = Tiles { map: &map, flags: &flags, extra: vec![(&extra, &flags)], events: &events };
        assert_eq!(wall_rects(Occluders::Impassable, &t).0, vec![[0.0, 0.0, 32.0, 32.0], [64.0, 0.0, 32.0, 32.0], [128.0, 0.0, 32.0, 32.0]]);
    }

    #[test]
    fn far_occluders_are_dropped_only_from_long_lists() {
        let few = Arc::new(vec![[0.0, 0.0, 32.0, 32.0], [9000.0, 9000.0, 32.0, 32.0]]);
        assert_eq!(near_view(&few, [0.0, 0.0, 640.0, 480.0]).len(), 2);
        let many: Arc<Vec<[f32; 4]>> = Arc::new((0..2000).map(|i| [i as f32 * 64.0, 0.0, 32.0, 32.0]).collect());
        let near = near_view(&many, [6400.0, 0.0, 640.0, 480.0]);
        assert!(near.len() < 40 && near.iter().all(|r| r[0] + 32.0 >= 6400.0 - 384.0 && r[0] <= 6400.0 + 640.0 + 384.0));
    }

    #[test]
    fn the_image_lines_up_with_screen_pixels() {
        let map = [100.0 * 32.0, 80.0 * 32.0];
        for (zoom, pan, ppp) in [(1.0, [-300.25, -77.5], 1.0), (0.37, [-10.3, -500.9], 1.0), (1.3, [-900.0, -40.0], 1.25), (2.0, [-64.0, -64.0], 1.0), (0.5, [12.5, 30.0], 1.5)] {
            let cam = Camera { pan, zoom };
            let origin = [210.5, 64.0];
            let rect = [origin[0], origin[1], origin[0] + 1000.0, origin[1] + 700.0];
            let v = view_for(&cam, origin, rect, map, ppp).unwrap();
            assert!(v.crisp);
            for (i, start, logical, pixels, screen) in [(0, v.x, v.w, v.pw, v.sx), (1, v.y, v.h, v.ph, v.sy)] {
                // The image starts on a screen pixel, and what it shows is
                // where the camera puts it: exactly, or within half a
                // pixel where that keeps the map's pixels whole.
                assert_eq!(screen, screen.round(), "zoom {zoom} axis {i}");
                let s = zoom as f64 * ppp as f64;
                let truly = (origin[i] as f64 + pan[i] as f64) * ppp as f64 + start as f64 * s;
                let slack = if s == s.round() { 0.501 } else { 0.01 };
                assert!((truly - screen as f64).abs() <= slack, "zoom {zoom} axis {i}: {truly} vs {screen}");
                if s == s.round() {
                    let texel = start as f64 * s;
                    assert!((texel - texel.round()).abs() < 1e-3, "zoom {zoom} axis {i}: map pixels are split");
                }
                // One image pixel per screen pixel.
                let per = logical as f64 * zoom as f64 * ppp as f64 / pixels as f64;
                assert!((per - 1.0).abs() < 1e-4, "zoom {zoom}: {per} screen pixels per image pixel");
                // The visible part of the map is covered.
                let lo = cam.screen_to_map(origin, [rect[0], rect[1]])[i].max(0.0);
                let hi = cam.screen_to_map(origin, [rect[2], rect[3]])[i].min(map[i]);
                assert!(start <= lo + 1e-3 && start + logical as f32 >= hi - 1e-3, "zoom {zoom} axis {i}");
            }
        }
    }

    #[test]
    fn close_zooms_and_large_screens_render_fewer_pixels() {
        let map = [200.0 * 32.0, 200.0 * 32.0];
        // Zoomed in past 2x: two image pixels per map pixel, magnified on screen.
        let cam = Camera { pan: [-4000.0, -4000.0], zoom: 6.0 };
        let v = view_for(&cam, [0.0, 0.0], [0.0, 0.0, 1200.0, 900.0], map, 1.0).unwrap();
        assert_eq!((v.pw, v.ph), (v.w * 2, v.h * 2));
        assert!(v.crisp && v.w == 200 && v.h == 150);
        // A 4K viewport at 2 pixels per map pixel is over the limit.
        let cam = Camera { pan: [-4000.0, -4000.0], zoom: 2.0 };
        let v = view_for(&cam, [0.0, 0.0], [0.0, 0.0, 3840.0, 2160.0], map, 1.0).unwrap();
        assert!(!v.crisp);
        assert!((v.pw * v.ph) as f64 <= MAX_PIXELS * 1.01 && (v.pw * v.ph) as f64 > MAX_PIXELS * 0.95);
        assert_eq!((v.w, v.h), (1920, 1080));
        // Looking past the map's edge, or away from it.
        let cam = Camera { pan: [100.0, 50.0], zoom: 1.0 };
        let v = view_for(&cam, [0.0, 0.0], [0.0, 0.0, 800.0, 600.0], [320.0, 320.0], 1.0).unwrap();
        assert_eq!((v.x, v.y, v.w, v.h, v.pw, v.ph, v.sx, v.sy), (0.0, 0.0, 320, 320, 320, 320, 100.0, 50.0));
        let cam = Camera { pan: [5000.0, 0.0], zoom: 1.0 };
        assert_eq!(view_for(&cam, [0.0, 0.0], [0.0, 0.0, 800.0, 600.0], [320.0, 320.0], 1.0), None);
    }

    #[test]
    fn unchanged_scenes_are_recognised() {
        let table = Arc::new(Table { xsize: 1, ysize: 1, zsize: 4, data: vec![0; 4] });
        let flags = flags_table(&[0; 4]);
        let tilemap = |ox: f32, map: &Arc<Table>| {
            Cmd::Tilemap(TilemapCmd {
                key: 1,
                above: false,
                map: map.clone(),
                flags: flags.clone(),
                tex: [1; 9],
                ox,
                oy: 0.0,
                offset: [0.0; 2],
                view: [32.0; 2],
                clip: [0.0, 0.0, 32.0, 32.0],
                anim: 0,
                tone: [0.0; 4],
            })
        };
        let quad = |x: f32| Cmd::Quad(Quad::image(2, [0.0, 0.0, 32.0, 32.0], [x, 0.0, 32.0, 32.0], [0.0, 0.0, 32.0, 32.0]));
        let light = |glow: f32| Cmd::Lighting(Lighting { glow, ..Default::default() });
        let a = [tilemap(0.0, &table), quad(1.0), light(0.5)];
        assert!(same_cmds(&a, &[tilemap(0.0, &table), quad(1.0), light(0.5)]));
        assert!(!same_cmds(&a, &[tilemap(1.0, &table), quad(1.0), light(0.5)]), "scrolled");
        assert!(!same_cmds(&a, &[tilemap(0.0, &table), quad(2.0), light(0.5)]), "an event moved");
        assert!(!same_cmds(&a, &[tilemap(0.0, &table), quad(1.0), light(0.6)]), "a light changed");
        let edited = Arc::new(Table { xsize: 1, ysize: 1, zsize: 4, data: vec![1, 0, 0, 0] });
        assert!(!same_cmds(&a, &[tilemap(0.0, &edited), quad(1.0), light(0.5)]), "tiles changed");
        assert!(!same_cmds(&a, &a[..2]));
    }

    #[test]
    fn the_parallax_is_pinned_to_the_map() {
        // A view starting 700 map pixels in shows the 512-wide image from
        // its texel 188 on; one starting left of the map shows it from 0.
        let q = parallax_quad(3, 512, 384, [-700.0, -100.0], [0.0, 0.0, 640.0, 480.0]);
        assert_eq!(q.wrap, Some([188.0, 100.0]));
        assert_eq!((q.pos, q.size, q.src), ([0.0, 0.0], [640.0, 480.0], [0.0, 0.0, 512.0, 384.0]));
        let q = parallax_quad(3, 512, 384, [40.0, 20.0], [40.0, 20.0, 320.0, 320.0]);
        assert_eq!((q.wrap, q.pos), (Some([0.0, 0.0]), [40.0, 20.0]));
    }

    #[test]
    fn event_tiles_use_the_sheet_layout_of_b_to_e() {
        assert_eq!(tile_src(0), [0.0, 0.0, 32.0, 32.0]);
        assert_eq!(tile_src(9), [32.0, 32.0, 32.0, 32.0]);
        assert_eq!(tile_src(128), [256.0, 0.0, 32.0, 32.0]);
        assert_eq!(tile_src(256 + 255), [480.0, 480.0, 32.0, 32.0]);
    }

    #[test]
    fn read_back_pixels_become_an_image() {
        let img = into_image(vec![1, 2, 3, 255, 4, 5, 6, 255], 2, 1);
        assert_eq!(img.size, [2, 1]);
        assert_eq!(img.pixels, vec![Color32::from_rgb(1, 2, 3), Color32::from_rgb(4, 5, 6)]);
    }

    #[test]
    fn render_options_are_read() {
        assert_eq!(parse_area("3, 4,10,20"), Some([3, 4, 10, 20]));
        for bad in ["", "1,2,3", "1,2,0,4", "1,2,3,x", "-1,2,3,4"] {
            assert_eq!(parse_area(bad), None, "{bad}");
        }
        assert_eq!(parse_point("12.5,18"), Some([12.5, 18.0]));
        assert_eq!(parse_point("12"), None);
        assert_eq!(parse_point("nan,1"), None);
    }

    #[test]
    fn layouts_keep_blocks_whole_and_images_bounded() {
        // At 1x a block of four tiles is 128 pixels and the image is the map.
        let l = layout(28, 24, 1.0);
        assert_eq!((l.unit, l.pw, l.ph, l.lowered), (128, 896, 768, false));
        assert_eq!(l.scale(), 1.0);
        assert_eq!(l.piece, 8);
        // Fractions round to whole pixels per block.
        let l = layout(45, 80, 0.5);
        assert_eq!((l.unit, l.pw, l.ph), (64, 720, 1280));
        // A huge map is scaled down to the limit, never over it.
        let l = layout(235, 280, 1.0);
        assert!(l.lowered && l.scale() < 0.5);
        let pixels = l.pw as f64 * l.ph as f64;
        assert!(pixels <= MAX_RENDER && pixels > MAX_RENDER * 0.95, "{pixels}");
        // Small scales still draw a bounded piece of the map at a time.
        let l = layout(235, 280, 0.02);
        assert_eq!((l.unit, l.piece), (3, PIECE_BLOCKS));
        assert!(!l.lowered);
        // Silly scales are brought into range.
        assert_eq!(layout(10, 10, 100.0).unit, 512);
        assert_eq!(layout(10, 10, 0.0001).unit, 1);
    }

    #[test]
    fn marks_draw_a_labelled_grid_with_lights_and_windows() {
        assert_eq!(grid_step(32.0), 5);
        assert_eq!(grid_step(15.5), 5);
        assert_eq!(grid_step(4.0), 10);
        assert_eq!(grid_step(0.7), 100);
        let mut c = Canvas { w: 320, h: 320, data: vec![0; 320 * 320 * 4] };
        // Tiles 3..13 at 1x: lines at tiles 5 and 10, a light on tile 8,8
        // and a window over tile 11,6.
        draw_marks(&mut c, [3, 3, 10, 10], 1.0, &[[8.0 * 32.0 + 16.0, 8.0 * 32.0 + 16.0]], &[[11.0 * 32.0, 6.0 * 32.0, 32.0, 32.0]]);
        let at = |x: usize, y: usize| [c.data[(y * 320 + x) * 4], c.data[(y * 320 + x) * 4 + 1], c.data[(y * 320 + x) * 4 + 2]];
        assert_ne!(at(64, 150), [0, 0, 0], "the line of tile 5");
        assert_ne!(at(150, 224), [0, 0, 0], "the line of tile 10");
        assert_eq!(at(100, 150), [0, 0, 0], "no line between them");
        assert_eq!(at(176, 176), [80, 240, 255], "the light's cross");
        assert_eq!(at(256, 96), [255, 110, 230], "the window's corner");
        // The label "5" right of its line: a full top row, then only the left pixel.
        assert_eq!(at(67, 1), [255, 235, 90]);
        assert_eq!(at(69, 1), [255, 235, 90]);
        assert_eq!(at(67, 2), [255, 235, 90]);
        assert_eq!(at(69, 2), [0, 0, 0]);
        // Drawing past the edges is cut off, not a panic.
        c.fill(-50, -50, 1000, 60, [255, 255, 255, 255]);
        c.number(315, 315, 123, 2, [255, 255, 255, 255]);
    }

    #[test]
    fn pieces_of_a_render_meet_without_a_seam() {
        let Some(mut r) = renderer() else { return };
        // The same lit floor drawn whole, and as the middle of a larger
        // view shifted by a block: the shared part is the same picture.
        let draw = |r: &mut Renderer, x: f32, w: u32| {
            let view = View { x, y: 0.0, w, h: 384, pw: w, ph: 384, sx: 0.0, sy: 0.0, crisp: true };
            let mut cmds = test_scene(&view, 6);
            for c in &mut cmds {
                match c {
                    Cmd::Lighting(l) => {
                        l.offset = [-x, 0.0];
                        for light in &mut l.lights {
                            light.pos[0] -= x;
                        }
                        for caster in &mut l.casters {
                            caster.feet[0] -= x;
                        }
                    }
                    Cmd::Quad(q) => q.color = [0.5, 0.5, 0.5, 1.0],
                    _ => {}
                }
            }
            let frame = Frame { width: w, height: 384, brightness: 1.0, rate: 60, ..Default::default() };
            r.apply(&frame);
            r.draw(&frame, &cmds, (w, 384));
            r.read_composited(w, 384, None, 1.0)
        };
        let (a, b) = (draw(&mut r, 0.0, 1024), draw(&mut r, 128.0, 896));
        let mut worst = 0;
        // Away from the views' own edges by the margin.
        for y in 0..384usize {
            for x in 512..640usize {
                for c in 0..3 {
                    let d = (a[(y * 1024 + x) * 4 + c] as i32 - b[(y * 896 + x - 128) * 4 + c] as i32).abs();
                    worst = worst.max(d);
                }
            }
        }
        assert!(worst <= 3, "pieces differ by {worst}");
    }

    fn renderer() -> Option<Renderer> {
        // Machines without a GPU skip these tests.
        rgx_gfx::render::headless_gpu().ok().map(|(d, q)| Renderer::new(d, q))
    }

    /// A lit scene the size of `view`: a grey floor, sprites, and lights
    /// with shadows over a grid of walls.
    fn test_scene(view: &View, lights: usize) -> Vec<Cmd> {
        let full = [0.0, 0.0, view.w as f32, view.h as f32];
        let mut cmds = vec![Cmd::Quad(Quad::solid(full, [0.8, 0.8, 0.8, 1.0], full))];
        let mut file = LightFile { ambient: [20, 24, 40], darkness: 0.9, shadows: true, ..Default::default() };
        file.windows.push(WindowDef { id: "w".into(), x: 6.0, y: 2.0, ..Default::default() });
        let entries: Vec<Entry> = (0..lights)
            .map(|i| {
                let (x, y) = ((i % 8) as f32 * 7.0 + 3.0, (i / 8) as f32 * 6.0 + 4.0);
                entry(LightDef { id: format!("l{i}"), x, y, radius: 5.0, color: [255, 180, 96], flicker: 0.3, ..Default::default() })
            })
            .collect();
        let occluders: Arc<Vec<[f32; 4]>> = Arc::new((0..200).map(|i| [(i % 20) as f32 * 96.0, (i / 20) as f32 * 112.0, 32.0, 32.0]).collect());
        let scene = Scene { events: &[], player: [5.0, 5.0] };
        let faces = Arc::new(Vec::new());
        let l = lighting(&LightScene { file: &file, entries: &entries, scene: &scene, frame: 40, origin: [0.0, 0.0], clip: full, map_size: [0.0; 2], occluders: &occluders, faces: &faces, characters: &[], panes: &[] });
        cmds.push(Cmd::Lighting(l.unwrap()));
        cmds
    }

    #[test]
    fn the_renderer_lights_the_scene() {
        let Some(mut r) = renderer() else { return };
        let view = View { x: 0.0, y: 0.0, w: 320, h: 240, pw: 480, ph: 360, sx: 0.0, sy: 0.0, crisp: true };
        let cmds = test_scene(&view, 1);
        let frame = Frame { width: view.w, height: view.h, brightness: 1.0, rate: 60, ..Default::default() };
        r.apply(&frame);
        r.draw(&frame, &cmds, (view.pw, view.ph));
        let img = into_image(r.read_composited(view.pw, view.ph, None, 1.0), view.pw, view.ph);
        assert_eq!(img.pixels.len(), 480 * 360);
        // The light sits at tile (3, 4): bright there, dark in a far corner.
        let at = |x: f32, y: f32| img.pixels[(y * 1.5) as usize * 480 + (x * 1.5) as usize];
        let (near, far) = (at(3.0 * 32.0 + 16.0, 4.0 * 32.0 + 40.0), at(310.0, 8.0));
        assert!(near.r() > far.r() + 60, "{near:?} vs {far:?}");
        assert!(far.r() < 200 && far.a() == 255, "{far:?}");
    }

    /// Prints what one preview frame costs at a 1920x1080 viewport:
    /// `cargo test -p rgx-editor --release preview_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn preview_cost_at_1080p() {
        let Some(mut r) = renderer() else { return };
        let view = View { x: 0.0, y: 0.0, w: 1920, h: 1080, pw: 1920, ph: 1080, sx: 0.0, sy: 0.0, crisp: true };
        let frame = Frame { width: view.w, height: view.h, brightness: 1.0, rate: 60, ..Default::default() };
        r.apply(&frame);
        for lights in [0, 8, 32] {
            let cmds = test_scene(&view, lights);
            let (mut draw, mut read, mut image) = (0.0, 0.0, 0.0);
            let n = 60;
            for i in 0..n + 5 {
                let t0 = Instant::now();
                r.draw(&frame, &cmds, (view.pw, view.ph));
                let t1 = Instant::now();
                let pixels = r.read_composited(view.pw, view.ph, None, 1.0);
                let t2 = Instant::now();
                let img = into_image(pixels, view.pw, view.ph);
                let t3 = Instant::now();
                assert_eq!(img.pixels.len(), 1920 * 1080);
                if i >= 5 {
                    draw += (t1 - t0).as_secs_f64();
                    read += (t2 - t1).as_secs_f64();
                    image += (t3 - t2).as_secs_f64();
                }
            }
            let ms = |v: f64| v * 1000.0 / n as f64;
            eprintln!(
                "1920x1080, {lights} shadowed lights + 1 window, 200 occluders: draw {:.2} ms, readback {:.2} ms, image {:.2} ms, total {:.2} ms",
                ms(draw),
                ms(read),
                ms(image),
                ms(draw + read + image)
            );
        }
    }
}
