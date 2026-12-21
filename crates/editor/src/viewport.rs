//! The map viewport: a loaded map with its textures, drawn with pan, zoom,
//! grid and event markers, plus the mouse side of editing (painting tools,
//! event selection and dragging).

use crate::doc::{ExtraLayer, MapDoc};
use crate::layers;
use crate::lightui;
use crate::rpg::{self, Event, Tileset};
use crate::tools::{Brush, LayerSel, Painter, Stroke as TileStroke, Target, Tool};
use crate::view::{retain_in_map, Camera, TILE};
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Sense, Shape, Stroke, TextureHandle, TextureOptions};
use rgx_core::vfs::{Context, Vfs};
use rgx_tilemap::{build, Layers, MapData, TileQuad, SHADOW};
use std::collections::{HashMap, HashSet};

pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp"];

/// A decoded image uploaded as an egui texture with nearest filtering.
#[derive(Clone)]
pub struct Tex {
    pub handle: TextureHandle,
    pub size: [f32; 2],
    /// Straight RGBA8, for the lighting preview's renderer.
    pub pixels: std::sync::Arc<Vec<u8>>,
}

pub fn decode_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Result<Tex, String> {
    let bmp = rgx_bitmap::Bitmap::decode(bytes)?;
    let size = [bmp.width() as usize, bmp.height() as usize];
    if size[0] == 0 || size[1] == 0 || bmp.data().len() < size[0] * size[1] * 4 {
        return Err("empty image".into());
    }
    let pixels = std::sync::Arc::new(bmp.data()[..size[0] * size[1] * 4].to_vec());
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
    let handle = ctx.load_texture(name, image, TextureOptions::NEAREST);
    Ok(Tex { handle, size: [size[0] as f32, size[1] as f32], pixels })
}

fn load_image(ctx: &egui::Context, vfs: &Vfs, logical: &str, map_id: u32, log: &mut Vec<String>) -> Option<Tex> {
    let Some(r) = vfs.resolve(logical, IMAGE_EXTS, Context { map_id: Some(map_id) }) else {
        log.push(format!("Image not found: {logical}"));
        return None;
    };
    let bytes = match vfs.read(&r) {
        Ok(b) => b,
        Err(e) => {
            log.push(format!("Could not read {}: {e}", r.path));
            return None;
        }
    };
    match decode_texture(ctx, &r.path, &bytes) {
        Ok(t) => Some(t),
        Err(e) => {
            log.push(format!("Could not decode {}: {e}", r.path));
            None
        }
    }
}

/// Viewport toggles shared by every map.
pub struct ViewOptions {
    pub grid: bool,
    pub markers: bool,
    /// Lighting preview; None: on for maps with lighting.
    pub lighting: Option<bool>,
}

impl Default for ViewOptions {
    fn default() -> Self {
        ViewOptions { grid: false, markers: true, lighting: None }
    }
}

/// Number of tilemap passes kept apart so texture batching never reorders them:
/// layer 0, layer 1, shadows (layer 3), layer 2.
const PASSES: usize = 4;
const PASS_LAYER: [usize; PASSES] = [0, 1, 3, 2];

/// Tool settings shared by every map.
pub struct ToolState {
    pub tool: Tool,
    pub layer: LayerSel,
    pub brush: Brush,
    /// Region id the Region tool paints.
    pub region: u8,
    /// Table the eraser and eyedropper work on, and the extra layer brushes
    /// prefer (see `layers.rs`).
    pub target: Target,
    /// Map tile under the pointer in the viewport, for the status bar.
    pub hover: Option<(usize, usize)>,
    /// The Lights tool's selection, clipboard and preset.
    pub light: lightui::LightState,
    /// The lighting preview's renderer.
    pub preview: crate::preview::Preview,
}

impl Default for ToolState {
    fn default() -> Self {
        ToolState {
            tool: Tool::Select,
            layer: LayerSel::Auto,
            brush: Brush::default(),
            region: 1,
            target: Target::Map,
            hover: None,
            light: lightui::LightState::default(),
            preview: Default::default(),
        }
    }
}

/// Another tileset's data and textures, for extra layers and the palette.
pub struct Sheetset {
    pub tileset: Option<Tileset>,
    pub sheets: [Option<Tex>; 9],
}

/// Extra layer passes: one per tile layer z 0, 1, 2.
const EXTRA_PASSES: usize = 3;

/// A mouse interaction in progress on the viewport.
enum Gesture {
    /// Pencil, eraser, shadow or region drag: changes apply as the pointer
    /// moves and become one undo step on release.
    Paint { stroke: TileStroke, last: (usize, usize), shadow_on: bool, target: Target, created: Option<Vec<ExtraLayer>> },
    /// Rectangle tool: corners, applied on release.
    Rect { start: (usize, usize), end: (usize, usize) },
    /// Dragging an event to another tile.
    MoveEvent { id: u32, to: (usize, usize) },
    /// Moving, resizing or aiming a light (one undo step).
    Light(lightui::Drag),
}

pub struct LoadedMap {
    pub id: u32,
    pub doc: MapDoc,
    pub tileset: Option<Tileset>,
    /// Copies of the map table holding only one pass's layer each.
    pass_data: [Vec<i16>; PASSES],
    pub(crate) sheets: [Option<Tex>; 9],
    /// Other tilesets by id, loaded as extra layers or the palette need them.
    pub(crate) foreign: HashMap<usize, Sheetset>,
    /// Per extra layer, copies of its table holding one tile layer each.
    extra_pass: Vec<[Vec<i16>; EXTRA_PASSES]>,
    /// Extra layers (by uid) and own tile layers hidden in the viewport.
    pub hidden: HashSet<u64>,
    pub own_hidden: [bool; 3],
    pub(crate) chars: HashMap<String, Option<Tex>>,
    /// The image behind the tiles, shown by the lighting preview.
    pub(crate) parallax: Option<Tex>,
    /// Visible tile range and the quads built for it (origin at its top-left
    /// tile): the map's own passes, then each extra layer's.
    cache: Option<([usize; 4], Vec<Layers>, Vec<Vec<Layers>>)>,
    pub camera: Camera,
    needs_fit: bool,
    /// Tile to centre on and zoom to use instead of fitting, applied once.
    pub initial_view: Option<([f32; 2], f32)>,
    /// Frames drawn with a non-empty viewport since loading.
    pub frames_drawn: u32,
    gesture: Option<Gesture>,
    /// Lighting preview state of this map.
    pub lit: lightui::MapLights,
    /// Goes up whenever tiles, layers or their tilesets change.
    pub tiles_rev: u64,
}

impl LoadedMap {
    pub fn load(
        ctx: &egui::Context,
        vfs: &Vfs,
        doc: MapDoc,
        tileset: Option<Tileset>,
        log: &mut Vec<String>,
    ) -> LoadedMap {
        let id = doc.id;
        let map = &doc.map;
        let pass_data = split_passes(&map.data.data, map.width * map.height);
        let extra_pass = Vec::new();
        let mut sheets: [Option<Tex>; 9] = Default::default();
        if let Some(ts) = &tileset {
            for (slot, name) in sheets.iter_mut().zip(&ts.sheet_names) {
                if !name.is_empty() {
                    *slot = load_image(ctx, vfs, &format!("Graphics/Tilesets/{name}"), id, log);
                }
            }
        } else {
            log.push(format!("Map {id:03}: tileset {} not found; tiles are not drawn", map.tileset_id));
        }
        let mut chars = HashMap::new();
        // The page the editor shows, and the one a new game does.
        for p in map.events.iter().flat_map(|ev| ev.pages.first().into_iter().chain(ev.start_page())) {
            let name = &p.graphic.character_name;
            if p.graphic.tile_id <= 0 && !name.is_empty() && !chars.contains_key(name) {
                let tex = load_image(ctx, vfs, &format!("Graphics/Characters/{name}"), id, log);
                chars.insert(name.clone(), tex);
            }
        }
        let parallax = match map.parallax_name.as_str() {
            "" => None,
            name => load_image(ctx, vfs, &format!("Graphics/Parallaxes/{name}"), id, log),
        };
        LoadedMap {
            id,
            parallax,
            doc,
            tileset,
            pass_data,
            extra_pass,
            sheets,
            foreign: HashMap::new(),
            hidden: HashSet::new(),
            own_hidden: [false; 3],
            chars,
            cache: None,
            camera: Camera::default(),
            needs_fit: true,
            initial_view: None,
            frames_drawn: 0,
            gesture: None,
            lit: lightui::MapLights::default(),
            tiles_rev: 0,
        }
    }

    /// Call after the tile table changed: the next frame rebuilds its quads.
    pub fn tiles_changed(&mut self) {
        let m = &self.doc.map;
        self.pass_data = split_passes(&m.data.data, m.width * m.height);
        let n = m.width * m.height;
        self.extra_pass = self
            .doc
            .extra
            .iter()
            .map(|l| std::array::from_fn(|z| {
                let mut d = vec![0i16; n * 4];
                if let Some(src) = l.data.data.get(z * n..(z + 1) * n) {
                    d[z * n..(z + 1) * n].copy_from_slice(src);
                }
                d
            }))
            .collect();
        self.cache = None;
        self.tiles_rev += 1;
    }

    /// Loads another tileset's sheets once (`ts` is its data, if any).
    pub fn ensure_tileset(&mut self, ctx: &egui::Context, vfs: &Vfs, id: usize, ts: Option<Tileset>, log: &mut Vec<String>) {
        if id == self.doc.map.tileset_id || self.foreign.contains_key(&id) {
            return;
        }
        let mut sheets: [Option<Tex>; 9] = Default::default();
        match &ts {
            Some(ts) => {
                for (slot, name) in sheets.iter_mut().zip(&ts.sheet_names) {
                    if !name.is_empty() {
                        *slot = load_image(ctx, vfs, &format!("Graphics/Tilesets/{name}"), self.id, log);
                    }
                }
            }
            None => log.push(format!("Map {:03}: tileset {id} not found", self.id)),
        }
        self.foreign.insert(id, Sheetset { tileset: ts, sheets });
        self.cache = None;
        self.tiles_rev += 1;
    }

    /// Sheets and flags of a tileset: the map's own or a loaded other one.
    pub fn sheets_for(&self, id: usize) -> Option<(&[Option<Tex>; 9], &[i16])> {
        if id == self.doc.map.tileset_id {
            return Some((&self.sheets, self.flags()));
        }
        let s = self.foreign.get(&id)?;
        Some((&s.sheets, s.tileset.as_ref().map_or(&[][..], |t| &t.flags[..])))
    }

    /// Loads the character sheet `name` if it is not loaded yet.
    pub fn ensure_char(&mut self, ctx: &egui::Context, vfs: &Vfs, name: &str, log: &mut Vec<String>) {
        if !name.is_empty() && !self.chars.contains_key(name) {
            let tex = load_image(ctx, vfs, &format!("Graphics/Characters/{name}"), self.id, log);
            self.chars.insert(name.to_string(), tex);
        }
    }

    /// Whether a mouse edit is in progress (keyboard edits wait for it).
    pub fn busy(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn request_fit(&mut self) {
        self.needs_fit = true;
    }

    pub(crate) fn flags(&self) -> &[i16] {
        self.tileset.as_ref().map_or(&[], |t| &t.flags)
    }

    fn pixel_size(&self) -> [f32; 2] {
        [self.doc.map.width as f32 * TILE, self.doc.map.height as f32 * TILE]
    }

    /// Builds (or reuses) the quads of every pass for a visible tile range.
    /// The caller hands them back with `return_quads`.
    fn take_quads(&mut self, range: [usize; 4]) -> (Vec<Layers>, Vec<Vec<Layers>>) {
        if self.extra_pass.len() != self.doc.extra.len() {
            self.tiles_changed();
        }
        match self.cache.take() {
            Some((r, q, e)) if r == range => (q, e),
            _ => {
                let [c0, c1, r0, r1] = range;
                let (ox, oy) = (c0 as f32 * TILE, r0 as f32 * TILE);
                let (w, h) = ((c1 - c0) as f32 * TILE, (r1 - r0) as f32 * TILE);
                let [mw, mh] = self.pixel_size();
                let (xsize, ysize) = (self.doc.map.width, self.doc.map.height);
                let one = |data: &[i16], flags: &[i16]| {
                    let md = MapData { xsize, ysize, zsize: 4, data };
                    let mut l = Layers::default();
                    build(&md, flags, ox, oy, w, h, 0, &mut l);
                    retain_in_map(&mut l.ground, ox, oy, mw, mh);
                    retain_in_map(&mut l.above, ox, oy, mw, mh);
                    l
                };
                let own = self.pass_data.iter().map(|d| one(d, self.flags())).collect();
                let extra = self
                    .doc
                    .extra
                    .iter()
                    .zip(&self.extra_pass)
                    .map(|(layer, passes)| {
                        let flags = self.sheets_for(layer.tileset_id).map_or(&[][..], |(_, f)| f);
                        passes.iter().map(|d| one(d, flags)).collect()
                    })
                    .collect();
                (own, extra)
            }
        }
    }

    fn return_quads(&mut self, range: [usize; 4], quads: (Vec<Layers>, Vec<Vec<Layers>>)) {
        self.cache = Some((range, quads.0, quads.1));
    }

    /// Value of tile layer `z` at (x, y).
    pub fn tile(&self, x: usize, y: usize, z: usize) -> i16 {
        self.doc.map.data.get(x, y, z)
    }
}

/// Copies of a 4-layer table, each holding only one render pass's layer.
fn split_passes(data: &[i16], layer_len: usize) -> [Vec<i16>; PASSES] {
    PASS_LAYER.map(|z| {
        let mut d = vec![0i16; layer_len * 4];
        if let Some(src) = data.get(z * layer_len..(z + 1) * layer_len) {
            d[z * layer_len..(z + 1) * layer_len].copy_from_slice(src);
        }
        d
    })
}

/// Collects quads into one mesh per texture.
pub(crate) struct Batcher<'a> {
    sheets: &'a [Option<Tex>; 9],
    meshes: Vec<Mesh>,
    shadow: Mesh,
    /// Multiplied into every tile added; used to fade layers not being edited.
    pub(crate) tint: Color32,
}

impl<'a> Batcher<'a> {
    pub(crate) fn new(sheets: &'a [Option<Tex>; 9]) -> Self {
        let meshes = sheets
            .iter()
            .map(|s| s.as_ref().map_or_else(Mesh::default, |t| Mesh::with_texture(t.handle.id())))
            .collect();
        Batcher { sheets, meshes, shadow: Mesh::default(), tint: Color32::WHITE }
    }

    /// `to_screen` maps a map-pixel rect [x, y, w, h] to a screen rect.
    pub(crate) fn add(&mut self, q: &TileQuad, ox: f32, oy: f32, to_screen: &impl Fn([f32; 4]) -> Rect) {
        let dst = to_screen([q.dst[0] + ox, q.dst[1] + oy, q.dst[2], q.dst[3]]);
        if q.sheet == SHADOW {
            self.shadow.add_colored_rect(dst, Color32::from_black_alpha(128));
            return;
        }
        let i = q.sheet as usize;
        let Some(Some(tex)) = self.sheets.get(i) else { return };
        let [sw, sh] = tex.size;
        let uv = Rect::from_min_max(
            egui::pos2(q.src[0] / sw, q.src[1] / sh),
            egui::pos2((q.src[0] + q.src[2]) / sw, (q.src[1] + q.src[3]) / sh),
        );
        self.meshes[i].add_rect_with_uv(dst, uv, self.tint);
    }

    pub(crate) fn flush(&mut self, painter: &egui::Painter) {
        for m in self.meshes.iter_mut().chain(std::iter::once(&mut self.shadow)) {
            if !m.is_empty() {
                let tex = m.texture_id;
                painter.add(Shape::mesh(std::mem::replace(m, Mesh::with_texture(tex))));
            }
        }
    }
}

/// One event's sprite in map pixels, plus its texture.
struct Sprite {
    event: usize,
    priority: i64,
    rect: [f32; 4],
    mesh: Option<Mesh>,
}

fn rect_of(cam: &Camera, origin: Pos2, r: [f32; 4]) -> Rect {
    let a = cam.map_to_screen([origin.x, origin.y], [r[0], r[1]]);
    let b = cam.map_to_screen([origin.x, origin.y], [r[0] + r[2], r[1] + r[3]]);
    Rect::from_min_max(egui::pos2(a[0], a[1]), egui::pos2(b[0], b[1]))
}

fn event_sprite(lm: &LoadedMap, index: usize, ev: &Event, to_screen: &impl Fn([f32; 4]) -> Rect) -> Sprite {
    let tile_rect = [ev.x as f32 * TILE, ev.y as f32 * TILE, TILE, TILE];
    let mut sprite = Sprite { event: index, priority: 1, rect: tile_rect, mesh: None };
    let Some(page) = ev.pages.first() else { return sprite };
    sprite.priority = page.priority_type;
    let g = &page.graphic;
    if g.tile_id > 0 {
        // Run the tilemap builder on a 1x1 map holding the tile on layer 2.
        let data = [0, 0, g.tile_id.clamp(0, i16::MAX as i32) as i16, 0];
        let md = MapData { xsize: 1, ysize: 1, zsize: 4, data: &data };
        let mut l = Layers::default();
        build(&md, lm.flags(), 0.0, 0.0, TILE, TILE, 0, &mut l);
        let mut b = Batcher::new(&lm.sheets);
        for q in l.ground.iter().chain(&l.above) {
            b.add(q, tile_rect[0], tile_rect[1], to_screen);
        }
        // A tile graphic comes from a single sheet.
        sprite.mesh = b.meshes.into_iter().find(|m| !m.is_empty());
        return sprite;
    }
    if g.character_name.is_empty() {
        return sprite;
    }
    let Some(Some(tex)) = lm.chars.get(&g.character_name) else { return sprite };
    let Some(cell) = rpg::character_cell(
        &g.character_name,
        g.character_index,
        g.direction,
        g.pattern,
        tex.size[0] as u32,
        tex.size[1] as u32,
    ) else {
        return sprite;
    };
    let [sx, sy, sw, sh] = cell.src;
    sprite.rect = rpg::character_dst(ev.x, ev.y, sw, sh, cell.object);
    let uv = Rect::from_min_max(
        egui::pos2(sx / tex.size[0], sy / tex.size[1]),
        egui::pos2((sx + sw) / tex.size[0], (sy + sh) / tex.size[1]),
    );
    let mut mesh = Mesh::with_texture(tex.handle.id());
    mesh.add_rect_with_uv(to_screen(sprite.rect), uv, Color32::WHITE);
    sprite.mesh = Some(mesh);
    sprite
}

/// Tile under a screen point, clamped to the map (for drags that leave it).
fn tile_clamped(cam: &Camera, o: [f32; 2], p: Pos2, w: usize, h: usize) -> (usize, usize) {
    let [mx, my] = cam.screen_to_map(o, [p.x, p.y]);
    let c = |v: f32, n: usize| -> usize {
        let t = (v / TILE).floor();
        if t.is_nan() || t < 0.0 {
            0
        } else {
            (t as usize).min(n.saturating_sub(1))
        }
    };
    (c(mx, w), c(my, h))
}

/// Shadow quarter (0 TL, 1 TR, 2 BL, 3 BR) under a screen point.
fn quarter_at(cam: &Camera, o: [f32; 2], p: Pos2) -> usize {
    let [mx, my] = cam.screen_to_map(o, [p.x, p.y]);
    let right = mx.rem_euclid(TILE) >= TILE / 2.0;
    let bottom = my.rem_euclid(TILE) >= TILE / 2.0;
    right as usize + 2 * bottom as usize
}

/// Cells on the straight line from `a` to `b`, both included.
pub fn line(a: (usize, usize), b: (usize, usize)) -> Vec<(usize, usize)> {
    let (mut x, mut y) = (a.0 as i64, a.1 as i64);
    let (x1, y1) = (b.0 as i64, b.1 as i64);
    let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
    let (sx, sy) = (if x < x1 { 1 } else { -1 }, if y < y1 { 1 } else { -1 });
    let mut err = dx + dy;
    let mut out = Vec::new();
    loop {
        out.push((x as usize, y as usize));
        if x == x1 && y == y1 {
            return out;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// Applies one pencil-like tool at a cell.
fn paint_cell(p: &mut Painter, tools: &ToolState, cell: (usize, usize), quarter: usize, shadow_on: bool) {
    let (x, y) = cell;
    match tools.tool {
        Tool::Pencil => p.stamp(&tools.brush, tools.layer, x, y),
        Tool::Eraser => p.erase(tools.layer, x, y),
        Tool::Shadow => p.shadow(x, y, quarter, shadow_on),
        Tool::Region => p.region(x, y, tools.region),
        _ => {}
    }
}

/// A distinct translucent colour per region id.
fn region_color(r: u16) -> Color32 {
    let h = (r as f32 * 0.618_034).fract();
    let (h6, s, v) = (h * 6.0, 0.75f32, 0.95f32);
    let c = v * s;
    let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let to = |f: f32| ((f + m) * 255.0) as u8;
    Color32::from_rgba_unmultiplied(to(r1), to(g1), to(b1), 110)
}

/// The viewport's view toggles and map summary, for the toolbar.
pub fn view_bar(ui: &mut egui::Ui, lm: &mut LoadedMap, opts: &mut ViewOptions) {
    if ui.button("⛶ Fit").on_hover_text("Fit the whole map in the viewport (F)").clicked() {
        lm.request_fit();
    }
    ui.checkbox(&mut opts.grid, "Grid").on_hover_text("Draw the tile grid");
    ui.checkbox(&mut opts.markers, "Events").on_hover_text("Outline the map's events");
    lightui::view_toggle(ui, lm, opts);
}

/// Draws the viewport for `lm` and handles its input. `selected` is the
/// selected event id. Returns lines for the Output Log.
pub fn show(
    ui: &mut egui::Ui,
    lm: &mut LoadedMap,
    opts: &mut ViewOptions,
    selected: &mut Option<u32>,
    tools: &mut ToolState,
) -> Vec<String> {
    let mut log = Vec::new();
    let avail = ui.available_size();
    let size = egui::vec2(avail.x.max(1.0), avail.y.max(1.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let origin = rect.min;
    let o = [origin.x, origin.y];
    let (mw_t, mh_t) = (lm.doc.map.width, lm.doc.map.height);

    if lm.needs_fit && rect.width() > 8.0 && rect.height() > 8.0 {
        let [mw, mh] = lm.pixel_size();
        lm.camera = match lm.initial_view.take() {
            Some(([tx, ty], zoom)) => {
                let zoom = zoom.clamp(crate::view::MIN_ZOOM, crate::view::MAX_ZOOM);
                let (cx, cy) = ((tx + 0.5) * TILE * zoom, (ty + 0.5) * TILE * zoom);
                Camera { pan: [rect.width() / 2.0 - cx, rect.height() / 2.0 - cy], zoom }
            }
            None => Camera::fit(rect.width(), rect.height(), mw, mh),
        };
        lm.needs_fit = false;
    }

    if let Some(p) = tools.light.center_on.take() {
        lightui::center(&mut lm.camera, p, rect.size());
    }
    crate::inject::record_view(ui.ctx(), o, lm.camera.pan, lm.camera.zoom);

    // Pan: middle or right drag, or space + left drag.
    let space = ui.input(|i| i.key_down(egui::Key::Space));
    let panning = response.dragged_by(egui::PointerButton::Middle)
        || response.dragged_by(egui::PointerButton::Secondary)
        || (space && response.dragged_by(egui::PointerButton::Primary));
    if panning {
        let d = response.drag_delta();
        lm.camera.pan[0] += d.x;
        lm.camera.pan[1] += d.y;
    }
    // Zoom about the cursor.
    if let Some(hover) = response.hover_pos() {
        let (scroll, pinch) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.003).exp();
        if factor != 1.0 {
            lm.camera.zoom_about(o, [hover.x, hover.y], factor);
        }
    }
    let cam = lm.camera;
    let hover_tile = response.hover_pos().and_then(|p| cam.screen_to_tile(o, [p.x, p.y], mw_t, mh_t));
    if tools.hover != hover_tile {
        tools.hover = hover_tile;
        // The status bar is drawn before the viewport: show the new tile.
        ui.ctx().request_repaint();
    }
    tools.light.hover = response.hover_pos().filter(|_| hover_tile.is_some()).map(|p| cam.screen_to_map(o, [p.x, p.y]));

    // ---- editing input (before drawing, so changes show this frame)
    let (pressed, down, pointer) =
        ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.latest_pos()));
    let press_here = pressed && response.hovered() && !space;
    let mut tiles_changed = false;
    let snap = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
    let shift = ui.input(|i| i.modifiers.shift);
    if press_here && lm.gesture.is_none() && tools.tool == Tool::Lights {
        if let Some(p) = pointer {
            lm.gesture = lightui::press(lm, &mut tools.light, &cam, origin, p, snap, shift).map(Gesture::Light);
        }
    } else if press_here && lm.gesture.is_none() {
        if let (Some(cell), Some(p)) = (hover_tile, pointer) {
            let foreign = &lm.foreign;
            let layer_name = |ts: usize| {
                foreign.get(&ts).and_then(|s| s.tileset.as_ref()).map_or_else(|| format!("Tileset {ts}"), |t| t.name.clone())
            };
            match tools.tool {
                Tool::Pencil | Tool::Eraser | Tool::Shadow | Tool::Region => {
                    let quarter = quarter_at(&cam, o, p);
                    let shadow_on = tools.tool == Tool::Shadow
                        && (lm.tile(cell.0, cell.1, 3) as u16) & (1 << quarter) == 0;
                    let (target, created) = layers::begin(&mut lm.doc, tools, layer_name);
                    let mut stroke = TileStroke::default();
                    if let Some(table) = lm.doc.table_mut(target) {
                        let mut painter = Painter::new(table, &mut stroke);
                        paint_cell(&mut painter, tools, cell, quarter, shadow_on);
                        painter.finish();
                    }
                    tiles_changed = true;
                    lm.gesture = Some(Gesture::Paint { stroke, last: cell, shadow_on, target, created });
                }
                Tool::Rect => lm.gesture = Some(Gesture::Rect { start: cell, end: cell }),
                Tool::Fill => {
                    let (target, created) = layers::begin(&mut lm.doc, tools, layer_name);
                    let mut stroke = TileStroke::default();
                    if let Some(table) = lm.doc.table_mut(target) {
                        let mut painter = Painter::new(table, &mut stroke);
                        painter.flood(&tools.brush, tools.layer, cell.0, cell.1);
                        painter.finish();
                    }
                    lm.doc.commit_stroke_on(target, &stroke, created);
                    tiles_changed = true;
                }
                Tool::Eyedropper => {
                    let (target, id, ts) = layers::pick(lm, tools.layer, tools.target, cell.0, cell.1);
                    tools.brush = Brush::single_from(id, ts);
                    tools.target = target;
                    let from = ts.map_or(String::new(), |t| format!(" (tileset {t})"));
                    log.push(format!("Picked tile {id}{from} at ({}, {})", cell.0, cell.1));
                }
                Tool::Lights => {}
                Tool::Select => {
                    let on_tile = lm.doc.map.events.iter().rev().find(|e| e.x == cell.0 as i32 && e.y == cell.1 as i32);
                    if let Some(ev) = on_tile {
                        *selected = Some(ev.id);
                        lm.gesture = Some(Gesture::MoveEvent { id: ev.id, to: cell });
                    }
                }
            }
        }
    }
    match lm.gesture.take() {
        Some(Gesture::Paint { mut stroke, last, shadow_on, target, created }) => {
            if let Some(p) = pointer {
                let cell = tile_clamped(&cam, o, p, mw_t, mh_t);
                let quarter = quarter_at(&cam, o, p);
                if let Some(table) = lm.doc.table_mut(target) {
                    let mut painter = Painter::new(table, &mut stroke);
                    if tools.tool == Tool::Shadow {
                        paint_cell(&mut painter, tools, cell, quarter, shadow_on);
                    } else if cell != last {
                        for c in line(last, cell).into_iter().skip(1) {
                            paint_cell(&mut painter, tools, c, quarter, shadow_on);
                        }
                    }
                    painter.finish();
                }
                tiles_changed |= !stroke.old.is_empty();
                if down {
                    lm.gesture = Some(Gesture::Paint { stroke, last: cell, shadow_on, target, created });
                } else {
                    lm.doc.commit_stroke_on(target, &stroke, created);
                    tiles_changed = true;
                }
            } else {
                lm.doc.commit_stroke_on(target, &stroke, created);
                tiles_changed = true;
            }
        }
        Some(Gesture::Rect { start, end }) => {
            let end = pointer.map_or(end, |p| tile_clamped(&cam, o, p, mw_t, mh_t));
            if down {
                lm.gesture = Some(Gesture::Rect { start, end });
            } else {
                let foreign = &lm.foreign;
                let layer_name = |ts: usize| {
                    foreign.get(&ts).and_then(|s| s.tileset.as_ref()).map_or_else(|| format!("Tileset {ts}"), |t| t.name.clone())
                };
                let (target, created) = layers::begin(&mut lm.doc, tools, layer_name);
                let mut stroke = TileStroke::default();
                if let Some(table) = lm.doc.table_mut(target) {
                    let mut painter = Painter::new(table, &mut stroke);
                    painter.rect(&tools.brush, tools.layer, start, end);
                    painter.finish();
                }
                lm.doc.commit_stroke_on(target, &stroke, created);
                tiles_changed = true;
            }
        }
        Some(Gesture::MoveEvent { id, to }) => {
            let to = pointer.map_or(to, |p| tile_clamped(&cam, o, p, mw_t, mh_t));
            if down {
                lm.gesture = Some(Gesture::MoveEvent { id, to });
            } else if let Some(ev) = lm.doc.event(id) {
                if (ev.x, ev.y) != (to.0 as i32, to.1 as i32) {
                    lm.doc.move_event(id, to.0 as i32, to.1 as i32);
                    log.push(format!("Moved event {id:03} to ({}, {})", to.0, to.1));
                }
            }
        }
        Some(Gesture::Light(d)) => {
            if down {
                if let Some(p) = pointer {
                    lightui::drag(lm, &mut tools.light, d, &cam, origin, p, snap);
                }
                lm.gesture = Some(Gesture::Light(d));
            } else {
                lightui::release(lm, &mut tools.light, d);
            }
        }
        None => {}
    }
    if tiles_changed {
        lm.tiles_changed();
    }

    // ---- drawing
    let painter = ui.painter_at(rect);
    let backdrop = if ui.visuals().dark_mode { Color32::from_rgb(22, 23, 26) } else { Color32::from_rgb(200, 203, 209) };
    painter.rect_filled(rect, 4.0f32, backdrop);
    let to_screen = |r: [f32; 4]| rect_of(&cam, origin, r);
    let [mw, mh] = lm.pixel_size();
    let map_rect = to_screen([0.0, 0.0, mw, mh]);
    painter.rect_filled(map_rect, 0.0f32, Color32::from_gray(8));

    let range = cam.visible_tiles(rect.width(), rect.height(), mw_t, mh_t);
    let (ox, oy) = (range[0] as f32 * TILE, range[2] as f32 * TILE);
    // The lighting preview draws the map itself, as the game does; the
    // tiles and sprites below are then left out.
    let lit = lightui::preview_on(lm, opts) && tools.preview.show(ui, &painter, lm, rect, &cam, origin, &mut log);
    let (passes, extra_passes) = if lit { Default::default() } else { lm.take_quads(range) };
    // With one layer chosen for a tile tool, the others are faded so paint
    // that would sit hidden under them can be seen. An extra layer as the
    // target with Auto fades everything but that layer.
    let target = layers::valid_target(&lm.doc, tools.target);
    let edited: Option<(Target, Option<usize>)> = match (tools.tool, tools.layer) {
        (Tool::Select | Tool::Shadow | Tool::Region | Tool::Lights, _) => None,
        (_, LayerSel::Auto) => (target != Target::Map).then_some((target, None)),
        (_, l) => Some((target, Some(l.z_for(0)))),
    };
    let tint = |t: Target, z: usize| match edited {
        Some((et, ez)) if et != t || ez.is_some_and(|ez| ez != z) => Color32::from_white_alpha(70),
        _ => Color32::WHITE,
    };
    let own_shown = |pass: usize| PASS_LAYER[pass] == 3 || !lm.own_hidden[PASS_LAYER[pass]];
    let extra_shown: Vec<bool> = lm.doc.extra.iter().map(|l| !lm.hidden.contains(&l.uid)).collect();
    let draw_tiles = |above: bool| {
        let mut batch = Batcher::new(&lm.sheets);
        for (i, pass) in passes.iter().enumerate().filter(|(i, _)| own_shown(*i)) {
            batch.tint = tint(Target::Map, PASS_LAYER[i]);
            for q in if above { &pass.above } else { &pass.ground } {
                batch.add(q, ox, oy, &to_screen);
            }
            batch.flush(&painter);
        }
        for (li, layer_passes) in extra_passes.iter().enumerate() {
            let (Some(true), Some(l)) = (extra_shown.get(li), lm.doc.extra.get(li)) else { continue };
            let Some((sheets, _)) = lm.sheets_for(l.tileset_id) else { continue };
            let mut batch = Batcher::new(sheets);
            for (z, pass) in layer_passes.iter().enumerate() {
                batch.tint = tint(Target::Extra(li), z);
                for q in if above { &pass.above } else { &pass.ground } {
                    batch.add(q, ox, oy, &to_screen);
                }
                batch.flush(&painter);
            }
        }
    };
    if !lit {
        // The parallax behind the tiles: repeated over the map from its
        // top-left corner, as the lighting preview draws it.
        if let Some(tex) = &lm.parallax {
            let [tw, th] = tex.size;
            let a = cam.screen_to_map(o, [rect.min.x, rect.min.y]);
            let b = cam.screen_to_map(o, [rect.max.x, rect.max.y]);
            let (x0, y0) = (a[0].max(0.0), a[1].max(0.0));
            let (x1, y1) = (b[0].min(mw), b[1].min(mh));
            let mut mesh = Mesh::with_texture(tex.handle.id());
            let mut y = (y0 / th).floor() * th;
            while y < y1 && tw >= 1.0 && th >= 1.0 {
                let mut x = (x0 / tw).floor() * tw;
                while x < x1 {
                    // Copies are cut off at the map's right and bottom edges.
                    let (w, h) = (tw.min(mw - x), th.min(mh - y));
                    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(w / tw, h / th));
                    mesh.add_rect_with_uv(to_screen([x, y, w, h]), uv, Color32::WHITE);
                    x += tw;
                }
                y += th;
            }
            painter.add(Shape::mesh(mesh));
        }
        draw_tiles(false);
    }

    // Events: below/same priority under the star tiles, above priority over them.
    let view_map = {
        let a = cam.screen_to_map(o, [rect.min.x, rect.min.y]);
        let b = cam.screen_to_map(o, [rect.max.x, rect.max.y]);
        [a[0], a[1], b[0], b[1]]
    };
    let events = &lm.doc.map.events;
    let mut sprites: Vec<Sprite> = events
        .iter()
        .enumerate()
        .map(|(i, ev)| event_sprite(lm, i, ev, &to_screen))
        .filter(|s| {
            let r = s.rect;
            r[0] < view_map[2] && r[0] + r[2] > view_map[0] && r[1] < view_map[3] && r[1] + r[3] > view_map[1]
        })
        .collect();
    sprites.sort_by_key(|s| (s.priority.clamp(0, 2), events[s.event].y, events[s.event].id));
    let draw_sprites = |sprites: &mut [Sprite], above: bool| {
        for s in sprites.iter_mut().filter(|s| (s.priority >= 2) == above) {
            if let Some(m) = s.mesh.take() {
                painter.add(Shape::mesh(m));
            }
        }
    };
    if !lit {
        draw_sprites(&mut sprites, false);
        draw_tiles(true);
        draw_sprites(&mut sprites, true);
    }
    let events = &lm.doc.map.events;

    let tile_px = TILE * cam.zoom;
    let [c0, c1, r0, r1] = range;
    // Regions while the Region tool is active.
    if tools.tool == Tool::Region {
        for y in r0..r1 {
            for x in c0..c1 {
                let region = (lm.tile(x, y, 3) as u16) >> 8;
                if region == 0 {
                    continue;
                }
                let cell = to_screen([x as f32 * TILE, y as f32 * TILE, TILE, TILE]);
                painter.rect_filled(cell, 0.0f32, region_color(region));
                if tile_px >= 14.0 {
                    painter.text(
                        cell.center(),
                        egui::Align2::CENTER_CENTER,
                        region.to_string(),
                        egui::FontId::monospace((tile_px * 0.4).clamp(8.0, 20.0)),
                        Color32::WHITE,
                    );
                }
            }
        }
    }

    // Grid.
    if opts.grid && tile_px >= 6.0 {
        let stroke = Stroke::new(1.0f32, Color32::from_white_alpha(48));
        let top = to_screen([0.0, r0 as f32 * TILE, 0.0, 0.0]).min.y;
        let bottom = to_screen([0.0, r1 as f32 * TILE, 0.0, 0.0]).min.y;
        let left = to_screen([c0 as f32 * TILE, 0.0, 0.0, 0.0]).min.x;
        let right = to_screen([c1 as f32 * TILE, 0.0, 0.0, 0.0]).min.x;
        for c in c0..=c1 {
            let x = to_screen([c as f32 * TILE, 0.0, 0.0, 0.0]).min.x;
            painter.line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], stroke);
        }
        for r in r0..=r1 {
            let y = to_screen([0.0, r as f32 * TILE, 0.0, 0.0]).min.y;
            painter.line_segment([egui::pos2(left, y), egui::pos2(right, y)], stroke);
        }
    }

    // Event markers and selection.
    for s in &sprites {
        let ev = &events[s.event];
        let tile = to_screen([ev.x as f32 * TILE, ev.y as f32 * TILE, TILE, TILE]);
        let has_graphic = ev.pages.first().is_some_and(|p| !p.graphic.is_empty());
        if opts.markers {
            if has_graphic {
                painter.rect_stroke(tile.shrink(0.5), 2.0f32, Stroke::new(1.0f32, Color32::from_rgba_unmultiplied(80, 200, 255, 160)));
            } else {
                let m = tile.shrink(tile.width() * 0.2);
                painter.rect_filled(m, 3.0f32, Color32::from_rgba_unmultiplied(80, 200, 255, 110));
                painter.rect_stroke(m, 3.0f32, Stroke::new(1.0f32, Color32::from_rgb(80, 200, 255)));
            }
        }
        if *selected == Some(ev.id) {
            painter.rect_stroke(tile, 2.0f32, Stroke::new(2.0f32, Color32::YELLOW));
            let sprite = to_screen(s.rect);
            if sprite != tile {
                painter.rect_stroke(sprite, 0.0f32, Stroke::new(1.0f32, Color32::from_rgba_unmultiplied(255, 255, 0, 140)));
            }
        }
    }

    // Tool previews.
    let cell_rect = |x0: usize, y0: usize, w: usize, h: usize| {
        to_screen([x0 as f32 * TILE, y0 as f32 * TILE, w as f32 * TILE, h as f32 * TILE])
    };
    let preview = Stroke::new(2.0f32, Color32::from_rgb(255, 160, 40));
    match &lm.gesture {
        Some(Gesture::Rect { start, end }) => {
            let (x0, y0) = (start.0.min(end.0), start.1.min(end.1));
            let (x1, y1) = (start.0.max(end.0), start.1.max(end.1));
            painter.rect_stroke(cell_rect(x0, y0, x1 - x0 + 1, y1 - y0 + 1), 0.0f32, preview);
        }
        Some(Gesture::MoveEvent { to, .. }) => {
            painter.rect_stroke(cell_rect(to.0, to.1, 1, 1), 2.0f32, Stroke::new(2.0f32, Color32::from_rgb(255, 255, 160)));
        }
        _ => {
            if let Some((x, y)) = hover_tile {
                let (w, h) = match tools.tool {
                    Tool::Pencil => (tools.brush.w.max(1), tools.brush.h.max(1)),
                    Tool::Select | Tool::Lights => (0, 0),
                    _ => (1, 1),
                };
                if w > 0 {
                    painter.rect_stroke(cell_rect(x, y, w, h), 0.0f32, preview);
                }
            }
        }
    }
    painter.rect_stroke(map_rect, 0.0f32, Stroke::new(1.0f32, Color32::from_gray(90)));
    if tools.tool == Tool::Lights {
        lightui::draw_gizmos(&painter, lm, &tools.light, &cam, origin);
        lightui::draw_marquee(&painter, &tools.light, &cam, origin);
    }

    // Picking in Select mode: the event on the clicked tile, else a sprite
    // under the cursor.
    if tools.tool == Tool::Select && response.clicked_by(egui::PointerButton::Primary) && !space {
        let click = response.interact_pointer_pos();
        let tile = click.and_then(|p| cam.screen_to_tile(o, [p.x, p.y], mw_t, mh_t));
        let on_tile =
            tile.and_then(|(x, y)| events.iter().rev().find(|e| e.x == x as i32 && e.y == y as i32).map(|e| e.id));
        let on_sprite = || {
            let p = click?;
            sprites.iter().rev().find(|s| to_screen(s.rect).contains(p)).map(|s| events[s.event].id)
        };
        *selected = on_tile.or_else(on_sprite);
    }

    // Status line.
    let light_hover = match (tools.tool, response.hover_pos()) {
        (Tool::Lights, Some(p)) => lightui::hover_text(lm, &cam, origin, p),
        _ => None,
    };
    let status = match hover_tile {
        Some((x, y)) => {
            let l3 = lm.tile(x, y, 3) as u16;
            let event = events.iter().find(|e| e.x == x as i32 && e.y == y as i32);
            let extra: String = lm
                .doc
                .extra
                .iter()
                .enumerate()
                .filter(|(_, l)| (0..3).any(|z| l.data.get(x, y, z) != 0))
                .map(|(i, l)| format!("   X{}: {}/{}/{}", i + 1, l.data.get(x, y, 0), l.data.get(x, y, 1), l.data.get(x, y, 2)))
                .collect();
            let light = light_hover.map_or(String::new(), |t| format!("   {t}"));
            format!(
                "({x}, {y})   L1: {}   L2: {}   L3: {}   shadow: {:04b}   region: {}{extra}{}{light}",
                lm.tile(x, y, 0),
                lm.tile(x, y, 1),
                lm.tile(x, y, 2),
                l3 & 0x0f,
                l3 >> 8,
                event.map_or(String::new(), |e| format!("   event {:03}", e.id)),
            )
        }
        None => match tools.tool {
            Tool::Lights => lightui::help().into(),
            _ => String::new(),
        },
    };
    // What is under the cursor, on a strip over the bottom of the viewport
    // rather than a row of its own.
    if !status.is_empty() {
        let v = ui.visuals();
        let color = if hover_tile.is_some() { v.strong_text_color() } else { v.text_color() };
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let galley = ui.painter().layout(status, font, color, rect.width() - 16.0);
        let pad = egui::vec2(6.0, 3.0);
        let at = egui::pos2(rect.left() + 6.0, rect.bottom() - 6.0 - galley.size().y - pad.y * 2.0);
        let bg = egui::Rect::from_min_size(at, galley.size() + pad * 2.0);
        let painter = ui.painter_at(rect);
        painter.rect_filled(bg, 4.0, egui::Color32::from_black_alpha(170));
        painter.galley(at + pad, galley, color);
    }
    if !lit {
        lm.return_quads(range, (passes, extra_passes));
    }
    lm.frames_drawn = lm.frames_drawn.saturating_add(1);
    if lm.gesture.is_some() {
        ui.ctx().request_repaint();
    }
    log
}

#[cfg(test)]
mod tests {
    use super::line;

    #[test]
    fn lines_are_connected() {
        assert_eq!(line((0, 0), (3, 0)), vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
        assert_eq!(line((2, 2), (2, 2)), vec![(2, 2)]);
        let l = line((5, 1), (0, 3));
        assert_eq!(l.first(), Some(&(5, 1)));
        assert_eq!(l.last(), Some(&(0, 3)));
        for w in l.windows(2) {
            let (a, b) = (w[0], w[1]);
            assert!(a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1);
        }
    }
}
