//! The Lights tool and the lighting panels: light and window gizmos and
//! their mouse handling in the viewport, whether the preview is on (it is
//! drawn by `preview.rs`), keyboard commands, the Details editors for a
//! light, a window and the map's lighting, and the `--script` light ops.
//!
//! Lights the map's events add (`<light ...>` comment tags and `[[graphic]]`
//! rules) show in the preview and as dashed gizmos; they are edited where
//! they come from (the event's comment, the rule in the map's settings).

use crate::cmdtext::{Ctx, Kind};
use crate::cmdui::search_popup;
use crate::graphic;
use crate::lightsel;
use crate::lights::{self, Ambient, Entry, Preset, Scene, SkyPreset, Source, TILE};
use crate::script::LightOp;
use crate::view::Camera;
use crate::viewport::{LoadedMap, ViewOptions};
use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, Ui};
use rgx_core::lights::{Cone, Fixture, Follow, GraphicLight, LightDef, LightFile, Occluders, Sky, WindowDef, WindowStyle};

pub use crate::lightsel::{Sel, Selection};

/// What Ctrl+C copied.
#[derive(Debug, Clone, PartialEq)]
pub enum Clip {
    Light(LightDef),
    Window(WindowDef),
    /// Several at once, the primary first.
    Group(Vec<Clip>),
}

/// Lights tool settings shared by every map.
pub struct LightState {
    /// The selected lights and windows (see `lightsel.rs`).
    pub sel: Selection,
    /// Ctrl+C / Ctrl+V, across maps.
    pub clip: Option<Clip>,
    /// What a click on empty space adds.
    pub preset: Preset,
    /// Map pixel to centre the viewport on (from the lights list).
    pub center_on: Option<[f32; 2]>,
    /// Map pixel under the pointer in the viewport, if any.
    pub hover: Option<[f32; 2]>,
    /// The light file as a move of the selection started (they move by the
    /// offset the grabbed one has moved from it).
    drag_from: Option<LightFile>,
    /// The pointer has left the dead zone of a press that may be a click.
    moved: bool,
    /// A marquee being dragged: its corners in map pixels.
    pub marquee: Option<([f32; 2], [f32; 2])>,
    /// Where a press that may be a click went down (screen).
    press_at: Option<Pos2>,
}

impl Default for LightState {
    fn default() -> Self {
        LightState {
            sel: Selection::default(),
            clip: None,
            preset: Preset::Torch,
            center_on: None,
            hover: None,
            drag_from: None,
            moved: false,
            marquee: None,
            press_at: None,
        }
    }
}

/// Per map: the player's preview spot.
#[derive(Default)]
pub struct MapLights {
    /// Tile where lights following the player are shown.
    pub player: [f32; 2],
    /// The game starts on this map, so the player is drawn there.
    pub start_map: bool,
    /// Whether a light file was found when the map loaded.
    pub had_file: bool,
    /// Why the map's light file could not be used, if it could not.
    pub file_error: Option<String>,
}

/// Whether the viewport shows the lighting preview for this map: as the
/// View option says, else when the map has lighting.
pub fn preview_on(lm: &LoadedMap, opts: &ViewOptions) -> bool {
    opts.lighting.unwrap_or(lm.lit.had_file || !lights::is_empty(&lm.doc.lights))
}

/// Drops a selection that no longer names a light or window (after undo,
/// map change).
pub fn fix_selection(lm: &LoadedMap, ls: &mut LightState) {
    let f = &lm.doc.lights;
    ls.sel.retain_valid(f.lights.len(), f.windows.len());
}

fn scene(lm: &LoadedMap) -> Scene<'_> {
    Scene { events: &lm.doc.map.events, player: lm.lit.player }
}

fn screen(cam: &Camera, origin: Pos2, p: [f32; 2]) -> Pos2 {
    let s = cam.map_to_screen([origin.x, origin.y], p);
    egui::pos2(s[0], s[1])
}

fn map_px(cam: &Camera, origin: Pos2, s: Pos2) -> [f32; 2] {
    cam.screen_to_map([origin.x, origin.y], [s.x, s.y])
}

fn angle_of(d: [f32; 2]) -> f32 {
    d[1].atan2(d[0]).to_degrees().rem_euclid(360.0)
}

fn polar(c: Pos2, deg: f32, r: f32) -> Pos2 {
    let a = deg.to_radians();
    c + egui::vec2(a.cos(), a.sin()) * r
}

/// Screen positions of a file light's gizmo and handles.
struct Handles {
    pos: Pos2,
    radius_h: Pos2,
    dir_h: Option<Pos2>,
    spread_h: Option<[Pos2; 2]>,
}

fn handles(lm: &LoadedMap, i: usize, cam: &Camera, origin: Pos2) -> Option<Handles> {
    let l = lm.doc.lights.lights.get(i)?;
    let pos = screen(cam, origin, scene(lm).pos(l)?);
    let radius = l.radius * TILE * cam.zoom;
    Some(match l.cone {
        Some(c) => Handles {
            pos,
            radius_h: polar(pos, c.direction, radius),
            dir_h: Some(polar(pos, c.direction, radius * 0.55)),
            spread_h: Some([polar(pos, c.direction - c.spread / 2.0, radius), polar(pos, c.direction + c.spread / 2.0, radius)]),
        },
        None => Handles { pos, radius_h: polar(pos, -45.0, radius), dir_h: None, spread_h: None },
    })
}

// ---- window geometry (map pixels)

/// Where a window and the light through it lie on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WinGeom {
    /// The window on the wall: left, top, right, bottom.
    pub rect: [f32; 4],
    /// Ends of the sill, where the floor below the window starts.
    pub sill: [[f32; 2]; 2],
    /// Middle of the sill: where the beam starts.
    pub base: [f32; 2],
    /// Unit vector the light travels along.
    pub dir: [f32; 2],
    /// The beam's footprint on the floor: the sill's ends, then the far
    /// edge's (right, left), a quad sheared along `dir`.
    pub quad: [[f32; 2]; 4],
    /// Middle of the far edge.
    pub far: [f32; 2],
}

/// Direction in degrees the light through `w` travels.
pub fn window_direction(w: &WindowDef, sky: &Sky) -> f32 {
    w.direction.unwrap_or(sky.direction)
}

pub fn win_geom(w: &WindowDef, sky: &Sky) -> WinGeom {
    let left = w.x * TILE;
    let bottom = (w.y + 1.0) * TILE;
    let rect = [left, bottom - w.height * TILE, left + w.width * TILE, bottom];
    let sill_y = bottom + w.drop * TILE;
    let shaft = w.light(sky).shaft;
    let half = shaft.map_or(w.width, |s| s.width) * TILE / 2.0;
    let spread = shaft.map_or(0.0, |s| s.spread);
    let base = [left + w.width * TILE / 2.0, sill_y];
    let a = window_direction(w, sky).to_radians();
    let dir = [a.cos(), a.sin()];
    let len = w.length.max(0.0) * TILE;
    let far = [base[0] + dir[0] * len, base[1] + dir[1] * len];
    let far_half = half + spread * len / 2.0;
    WinGeom {
        rect,
        sill: [[left, sill_y], [left + w.width * TILE, sill_y]],
        base,
        dir,
        quad: [[base[0] - half, sill_y], [base[0] + half, sill_y], [far[0] + far_half, far[1]], [far[0] - far_half, far[1]]],
        far,
    }
}

/// Map pixel of the direction handle: part way along the beam.
fn win_dir_handle(g: &WinGeom, w: &WindowDef) -> [f32; 2] {
    let d = w.length.max(0.0) * TILE * 0.55;
    [g.base[0] + g.dir[0] * d, g.base[1] + g.dir[1] * d]
}

/// A window's bottom-left tile when its top-left corner is dragged to map
/// pixel `top_left`: whole tiles, or hundredths when `free`.
pub fn window_pos(top_left: [f32; 2], height: f32, free: bool) -> (f32, f32) {
    let x = top_left[0] / TILE;
    let y = top_left[1] / TILE + height - 1.0;
    if free {
        ((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0)
    } else {
        (x.round(), y.round())
    }
}

/// The beam length for the pointer at `rel` from the sill's middle: how far
/// along the light's direction it is, in half tiles (hundredths when `free`).
pub fn window_length(rel: [f32; 2], dir: [f32; 2], free: bool) -> f32 {
    let t = (rel[0] * dir[0] + rel[1] * dir[1]) / TILE;
    let t = if free { (t * 100.0).round() / 100.0 } else { (t * 2.0).round() / 2.0 };
    t.max(0.5)
}

/// The beam direction for the pointer at `rel` from the sill's middle: 5
/// degree steps, whole degrees when `free`.
pub fn window_aim(rel: [f32; 2], free: bool) -> f32 {
    let a = angle_of(rel);
    (if free { a.round() } else { (a / 5.0).round() * 5.0 }).rem_euclid(360.0)
}

fn win_screen_rect(g: &WinGeom, cam: &Camera, origin: Pos2) -> Rect {
    Rect::from_min_max(screen(cam, origin, [g.rect[0], g.rect[1]]), screen(cam, origin, [g.rect[2], g.rect[3]]))
}

/// Screen position of the player badge: beside the player's tile centre, so
/// it stays apart from the icon of a light following the player.
fn badge_pos(lm: &LoadedMap, cam: &Camera, origin: Pos2) -> Pos2 {
    let p = lm.lit.player;
    screen(cam, origin, [p[0] * TILE + TILE / 2.0, p[1] * TILE + TILE / 2.0]) + egui::vec2(-14.0, 14.0)
}

/// What a press on a light or window does if the pointer is let go
/// without moving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// Ctrl/Shift: takes it in or out of the selection.
    Toggle,
    /// A plain press on one of several selected: selects only it.
    Only,
}

/// How far (screen points) the pointer may wander before a press that may
/// be a click becomes a drag.
const DEAD_ZONE: f32 = 4.0;

/// A drag in progress with the Lights tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    /// Moving light `i` (and the rest of the selection with it); `grab` is
    /// the light's position minus the pointer's (map pixels).
    Move { i: usize, grab: [f32; 2], click: Option<Click> },
    Radius { i: usize },
    Direction { i: usize },
    Spread { i: usize },
    /// Moving window `i` (and the rest of the selection); `grab` is its
    /// top-left corner minus the pointer (map pixels).
    WinMove { i: usize, grab: [f32; 2], click: Option<Click> },
    /// The far end of window `i`'s beam: its length.
    WinLength { i: usize },
    /// Window `i`'s beam direction (gives it its own direction).
    WinAim { i: usize },
    /// The player's preview spot (not saved).
    Player { grab: [f32; 2] },
    /// A selection rectangle (`ls.marquee`); `add` keeps what was selected.
    Marquee { add: bool },
}

fn merge_key(i: usize) -> Option<String> {
    Some(format!("light-drag:{i}"))
}

fn win_merge_key(i: usize) -> Option<String> {
    Some(format!("window-drag:{i}"))
}

const HIT: f32 = 9.0;

/// Selected but not the primary: a paler yellow.
const SECONDARY: Color32 = Color32::from_rgb(255, 238, 160);

/// What a press on selectable `s` does to the selection now, and what it
/// does on release if the pointer stays put. `toggle` is Ctrl or Shift.
fn press_on(sel: &mut Selection, s: Sel, toggle: bool) -> Option<Click> {
    if toggle {
        Some(Click::Toggle)
    } else if sel.contains(s) && sel.len() > 1 {
        sel.focus(s);
        Some(Click::Only)
    } else {
        sel.set(Some(s));
        None
    }
}

/// Starts moving the selection (or what a pending click may add to it).
fn start_move(lm: &mut LoadedMap, ls: &mut LightState, p: Pos2) {
    lm.doc.seal();
    ls.drag_from = Some(lm.doc.lights.clone());
    ls.moved = false;
    ls.press_at = Some(p);
}

/// A press of the primary button with the Lights tool at screen point `p`.
/// `snap` (Ctrl) puts new lights on tile centres; Ctrl or `shift` on a
/// light or window toggles it in the selection, Shift on empty space drags
/// a marquee that adds to it.
pub fn press(lm: &mut LoadedMap, ls: &mut LightState, cam: &Camera, origin: Pos2, p: Pos2, snap: bool, shift: bool) -> Option<Drag> {
    fix_selection(lm, ls);
    ls.marquee = None;
    ls.drag_from = None;
    ls.press_at = None;
    let toggle = snap || shift;
    let near = |q: Pos2| q.distance(p) <= HIT;
    // Handles of the primary selection first, then any light, then the player, then windows.
    match ls.sel.primary() {
        Some(Sel::Light(i)) => {
            if let Some(h) = handles(lm, i, cam, origin) {
                if h.spread_h.is_some_and(|s| s.iter().any(|&q| near(q))) {
                    lm.doc.seal();
                    return Some(Drag::Spread { i });
                }
                if h.dir_h.is_some_and(near) {
                    lm.doc.seal();
                    return Some(Drag::Direction { i });
                }
                if near(h.radius_h) {
                    lm.doc.seal();
                    return Some(Drag::Radius { i });
                }
            }
        }
        Some(Sel::Window(i)) => {
            let w = &lm.doc.lights.windows[i];
            let g = win_geom(w, &lm.doc.lights.sky);
            if near(screen(cam, origin, g.far)) {
                lm.doc.seal();
                return Some(Drag::WinLength { i });
            }
            if near(screen(cam, origin, win_dir_handle(&g, w))) {
                lm.doc.seal();
                return Some(Drag::WinAim { i });
            }
        }
        None => {}
    }
    let m = map_px(cam, origin, p);
    let player = [lm.lit.player[0] * TILE + TILE / 2.0, lm.lit.player[1] * TILE + TILE / 2.0];
    if badge_pos(lm, cam, origin).distance(p) <= HIT {
        return Some(Drag::Player { grab: [player[0] - m[0], player[1] - m[1]] });
    }
    let sc = scene(lm);
    let hit = lm
        .doc
        .lights
        .lights
        .iter()
        .enumerate()
        .filter_map(|(i, l)| Some((i, screen(cam, origin, sc.pos(l)?))))
        .filter(|(_, q)| q.distance(p) <= HIT + 2.0)
        .min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)));
    if let Some((i, q)) = hit {
        let click = press_on(&mut ls.sel, Sel::Light(i), toggle);
        start_move(lm, ls, p);
        let qm = map_px(cam, origin, q);
        return Some(Drag::Move { i, grab: [qm[0] - m[0], qm[1] - m[1]], click });
    }
    if let Some(i) = window_at(lm, cam, origin, p) {
        let click = press_on(&mut ls.sel, Sel::Window(i), toggle);
        start_move(lm, ls, p);
        let g = win_geom(&lm.doc.lights.windows[i], &lm.doc.lights.sky);
        return Some(Drag::WinMove { i, grab: [g.rect[0] - m[0], g.rect[1] - m[1]], click });
    }
    // Shift on empty space, or any press off the map: a marquee.
    let (w, h) = (lm.doc.map.width as f32 * TILE, lm.doc.map.height as f32 * TILE);
    let off_map = !(0.0..w).contains(&m[0]) || !(0.0..h).contains(&m[1]);
    if shift || off_map {
        if !shift {
            ls.sel.clear();
        }
        ls.marquee = Some((m, m));
        return Some(Drag::Marquee { add: shift });
    }
    // Empty space inside the map: a new light or window from the preset.
    lm.doc.seal();
    if ls.preset == Preset::Window {
        let (tx, ty) = ((m[0] / TILE).floor(), (m[1] / TILE).floor());
        let i = lm.doc.lights.windows.len();
        let win = WindowDef { id: lights::new_window_id(&lm.doc.lights, "window"), ..Preset::window(tx, ty) };
        lm.doc.edit_lights(win_merge_key(i), |f| f.windows.push(win));
        ls.sel.set(Some(Sel::Window(i)));
        ls.drag_from = Some(lm.doc.lights.clone());
        return Some(Drag::WinMove { i, grab: [tx * TILE - m[0], ty * TILE - m[1]], click: None });
    }
    let (x, y) = tile_pos(m, snap);
    let i = lm.doc.lights.lights.len();
    let l = LightDef { id: lights::new_id(&lm.doc.lights, ls.preset.name()), x, y, ..ls.preset.light() };
    lm.doc.edit_lights(merge_key(i), |f| f.lights.push(l));
    ls.sel.set(Some(Sel::Light(i)));
    ls.drag_from = Some(lm.doc.lights.clone());
    Some(Drag::Move { i, grab: [0.0, 0.0], click: None })
}

/// The window whose rectangle on the wall holds screen point `p` (the
/// topmost, i.e. last, when they overlap).
fn window_at(lm: &LoadedMap, cam: &Camera, origin: Pos2, p: Pos2) -> Option<usize> {
    let sky = &lm.doc.lights.sky;
    lm.doc.lights.windows.iter().enumerate().rev().find_map(|(i, w)| {
        win_screen_rect(&win_geom(w, sky), cam, origin).expand(2.0).contains(p).then_some(i)
    })
}

/// A light's tile position for map pixel `m` (tile centres with `snap`).
fn tile_pos(m: [f32; 2], snap: bool) -> (f32, f32) {
    let t = |v: f32| {
        let t = v / TILE - 0.5;
        if snap {
            t.round()
        } else {
            (t * 100.0).round() / 100.0
        }
    };
    (t(m[0]), t(m[1]))
}

fn snap_to(v: f32, step: f32, on: bool) -> f32 {
    if on {
        (v / step).round() * step
    } else {
        v
    }
}

/// Continues a window drag. Windows snap to whole tiles (lengths to half
/// tiles, directions to 5 degrees) unless `free`.
fn drag_window(lm: &mut LoadedMap, ls: &LightState, d: Drag, m: [f32; 2], free: bool) {
    let (Drag::WinMove { i, .. } | Drag::WinLength { i } | Drag::WinAim { i }) = d else { return };
    let Some(w) = lm.doc.lights.windows.get(i) else { return };
    let mut w = w.clone();
    let g = win_geom(&w, &lm.doc.lights.sky);
    let rel = [m[0] - g.base[0], m[1] - g.base[1]];
    match d {
        Drag::WinMove { grab, .. } => {
            let (x, y) = window_pos([m[0] + grab[0], m[1] + grab[1]], w.height, free);
            w.x = x;
            w.y = y;
        }
        Drag::WinLength { .. } => w.length = window_length(rel, g.dir, free),
        Drag::WinAim { .. } => w.direction = Some(window_aim(rel, free)),
        _ => {}
    }
    let group = matches!(d, Drag::WinMove { .. });
    lm.doc.edit_lights(win_merge_key(i), |f| {
        f.windows[i] = w;
        if group {
            move_rest(f, ls, Sel::Window(i));
        }
    });
}

/// Moves the selection other than `grabbed` by as much as `grabbed` has
/// moved since the drag started.
fn move_rest(f: &mut LightFile, ls: &LightState, grabbed: Sel) {
    let Some(from) = &ls.drag_from else { return };
    if ls.sel.len() < 2 || !ls.sel.contains(grabbed) {
        return;
    }
    let Some(d) = lightsel::moved_by(from, f, grabbed) else { return };
    let rest: Vec<Sel> = ls.sel.iter().filter(|&s| s != grabbed).collect();
    lightsel::offset_items(f, from, &rest, d);
}

/// Whether a drag that may still be a click should move things yet; the
/// first time it should, a Ctrl/Shift press adds what it grabbed.
fn past_dead_zone(ls: &mut LightState, d: Drag, p: Pos2) -> bool {
    let (s, click) = match d {
        Drag::Move { i, click, .. } => (Sel::Light(i), click),
        Drag::WinMove { i, click, .. } => (Sel::Window(i), click),
        _ => return true,
    };
    if click.is_none() || ls.moved {
        return true;
    }
    if ls.press_at.is_some_and(|q| q.distance(p) < DEAD_ZONE) {
        return false;
    }
    ls.moved = true;
    if !ls.sel.contains(s) {
        ls.sel.focus(s);
    }
    true
}

/// Continues a drag with the pointer at `p`.
pub fn drag(lm: &mut LoadedMap, ls: &mut LightState, d: Drag, cam: &Camera, origin: Pos2, p: Pos2, snap: bool) {
    let m = map_px(cam, origin, p);
    if let Drag::Marquee { .. } = d {
        if let Some((a, _)) = ls.marquee {
            ls.marquee = Some((a, m));
        }
        return;
    }
    if !past_dead_zone(ls, d, p) {
        return;
    }
    if let Drag::Player { grab } = d {
        let (x, y) = tile_pos([m[0] + grab[0], m[1] + grab[1]], snap);
        let (w, h) = (lm.doc.map.width as f32, lm.doc.map.height as f32);
        lm.lit.player = [x.clamp(0.0, (w - 1.0).max(0.0)), y.clamp(0.0, (h - 1.0).max(0.0))];
        return;
    }
    let i = match d {
        Drag::Move { i, .. } | Drag::Radius { i } | Drag::Direction { i } | Drag::Spread { i } => i,
        Drag::WinMove { .. } | Drag::WinLength { .. } | Drag::WinAim { .. } => return drag_window(lm, ls, d, m, snap),
        Drag::Player { .. } | Drag::Marquee { .. } => return,
    };
    let Some(l) = lm.doc.lights.lights.get(i) else { return };
    let sc = scene(lm);
    let (Some(pos), Some(anchor)) = (sc.pos(l), sc.anchor(l)) else { return };
    let mut l = l.clone();
    let rel = [m[0] - pos[0], m[1] - pos[1]];
    match d {
        Drag::Move { grab, .. } => {
            let to = [m[0] + grab[0], m[1] + grab[1]];
            if l.follow == Follow::None {
                let (x, y) = tile_pos([to[0] - l.offset[0], to[1] - l.offset[1]], snap);
                l.x = x;
                l.y = y;
            } else {
                // Moves the offset from what it follows.
                l.offset = [snap_to((to[0] - anchor[0]).round(), 8.0, snap), snap_to((to[1] - anchor[1]).round(), 8.0, snap)];
            }
        }
        Drag::Radius { .. } => {
            let r = (rel[0] * rel[0] + rel[1] * rel[1]).sqrt() / TILE;
            l.radius = snap_to(r, 0.5, snap).max(0.25);
            l.radius = (l.radius * 100.0).round() / 100.0;
        }
        Drag::Direction { .. } => {
            if let Some(c) = &mut l.cone {
                c.direction = snap_to(angle_of(rel).round(), 15.0, snap).rem_euclid(360.0);
            }
        }
        Drag::Spread { .. } => {
            if let Some(c) = &mut l.cone {
                let diff = (angle_of(rel) - c.direction + 540.0).rem_euclid(360.0) - 180.0;
                c.spread = snap_to((diff.abs() * 2.0).round(), 5.0, snap).clamp(1.0, 360.0);
            }
        }
        _ => {}
    }
    let group = matches!(d, Drag::Move { .. });
    lm.doc.edit_lights(merge_key(i), |f| {
        f.lights[i] = l;
        if group {
            move_rest(f, ls, Sel::Light(i));
        }
    });
}

/// Ends a drag: a press that stayed put acts as a click, a marquee selects
/// what it covers.
pub fn release(lm: &mut LoadedMap, ls: &mut LightState, d: Drag) {
    let click = match d {
        Drag::Move { i, click: Some(c), .. } => Some((Sel::Light(i), c)),
        Drag::WinMove { i, click: Some(c), .. } => Some((Sel::Window(i), c)),
        _ => None,
    };
    if let (Some((s, c)), false) = (click, ls.moved) {
        match c {
            Click::Toggle => ls.sel.toggle(s),
            Click::Only => ls.sel.set(Some(s)),
        }
    }
    if let (Drag::Marquee { add }, Some((a, b))) = (d, ls.marquee.take()) {
        let hits = marquee_select(lm, lightsel::rect_of(a, b));
        if add {
            for s in hits {
                ls.sel.add(s);
            }
        } else {
            ls.sel.set_all(hits);
        }
    }
    ls.drag_from = None;
    ls.press_at = None;
    ls.moved = false;
    lm.doc.seal_lights();
}

/// The map's lights and windows inside marquee `r` (map pixels).
fn marquee_select(lm: &LoadedMap, r: [f32; 4]) -> Vec<Sel> {
    let sc = scene(lm);
    let f = &lm.doc.lights;
    let lights: Vec<Option<[f32; 2]>> = f.lights.iter().map(|l| sc.pos(l)).collect();
    let windows: Vec<[f32; 4]> = f.windows.iter().map(|w| win_geom(w, &f.sky).rect).collect();
    lightsel::marquee_hits(r, &lights, &windows)
}

/// A colour that reads on both dark and light ground: the light's own,
/// lifted towards white.
fn gizmo_color(c: [u8; 3]) -> Color32 {
    let lift = |v: u8| (v as u16 + (255 - v as u16) * 2 / 3) as u8;
    Color32::from_rgb(lift(c[0]), lift(c[1]), lift(c[2]))
}

fn outlined_circle(painter: &egui::Painter, c: Pos2, r: f32, color: Color32, width: f32) {
    painter.circle_stroke(c, r, Stroke::new(width + 2.0, Color32::from_black_alpha(150)));
    painter.circle_stroke(c, r, Stroke::new(width, color));
}

fn outlined_line(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32) {
    painter.line_segment([a, b], Stroke::new(3.0f32, Color32::from_black_alpha(150)));
    painter.line_segment([a, b], Stroke::new(1.2f32, color));
}

fn outlined_dashed(painter: &egui::Painter, pts: &[Pos2], color: Color32) {
    painter.add(Shape::line(pts.to_vec(), Stroke::new(3.0f32, Color32::from_black_alpha(120))));
    painter.extend(Shape::dashed_line(pts, Stroke::new(1.2f32, color), 6.0, 4.0));
}

fn label(painter: &egui::Painter, at: Pos2, text: &str, color: Color32) {
    let font = egui::FontId::proportional(11.0);
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    let r = Rect::from_min_size(at, galley.size()).expand(2.0);
    painter.rect_filled(r, 3.0, Color32::from_black_alpha(170));
    painter.galley(at, galley, color);
}

fn square_handle(painter: &egui::Painter, at: Pos2, color: Color32) {
    let sq = Rect::from_center_size(at, egui::vec2(9.0, 9.0));
    painter.rect_filled(sq, 1.0, color);
    painter.rect_stroke(sq, 1.0, Stroke::new(1.0f32, Color32::BLACK));
}

fn diamond_handle(painter: &egui::Painter, d: Pos2, color: Color32) {
    let k = 6.0;
    let pts = vec![d + egui::vec2(0.0, -k), d + egui::vec2(k, 0.0), d + egui::vec2(0.0, k), d + egui::vec2(-k, 0.0)];
    painter.add(Shape::convex_polygon(pts, color, Stroke::new(1.0f32, Color32::BLACK)));
}

/// A window's gizmo: its rectangle on the wall, the sill below it and the
/// outline of the beam's footprint; highlighted when selected, with
/// handles when it is the primary selection.
fn draw_window(painter: &egui::Painter, w: &WindowDef, sky: &Sky, sel: bool, primary: bool, cam: &Camera, origin: Pos2) {
    let yellow = Color32::from_rgb(255, 220, 60);
    let g = win_geom(w, sky);
    let col = if sel { if primary { yellow } else { SECONDARY } } else { gizmo_color(w.color.unwrap_or(sky.color)) };
    let s = |p: [f32; 2]| screen(cam, origin, p);
    // The beam's footprint.
    let mut quad: Vec<Pos2> = g.quad.iter().map(|&p| s(p)).collect();
    quad.push(quad[0]);
    outlined_dashed(painter, &quad, col.gamma_multiply(if sel { 1.0 } else { 0.75 }));
    // The window itself (dashed when the map's art draws it).
    let r = win_screen_rect(&g, cam, origin);
    if w.style == WindowStyle::None {
        let pts = vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        outlined_dashed(painter, &pts, col);
    } else {
        painter.rect_stroke(r, 1.0, Stroke::new(3.5f32, Color32::from_black_alpha(160)));
        painter.rect_stroke(r, 1.0, Stroke::new(if primary { 2.5f32 } else if sel { 2.0 } else { 1.5 }, col));
    }
    // The sill, and the wall between it and the window.
    let (a, b) = (s(g.sill[0]), s(g.sill[1]));
    if w.drop > 0.0 {
        outlined_dashed(painter, &[r.center_bottom(), s(g.base)], col.gamma_multiply(0.6));
    }
    outlined_line(painter, a, b, col);
    for e in [a, b] {
        outlined_line(painter, e + egui::vec2(0.0, -3.0), e + egui::vec2(0.0, 3.0), col);
    }
    if sel && !primary {
        label(painter, r.right_top() + egui::vec2(4.0, -2.0), &w.id, SECONDARY);
    }
    if primary {
        label(painter, r.right_top() + egui::vec2(4.0, -2.0), &w.id, yellow);
        let far = s(g.far);
        outlined_line(painter, s(g.base), far, yellow.gamma_multiply(0.8));
        diamond_handle(painter, s(win_dir_handle(&g, w)), if w.direction.is_some() { yellow } else { Color32::from_rgb(180, 200, 255) });
        square_handle(painter, far, yellow);
    }
}

/// The Lights tool's overlay: every light with its reach, every window with
/// its beam, handles on the selection, the player's preview spot.
pub fn draw_gizmos(painter: &egui::Painter, lm: &LoadedMap, ls: &LightState, cam: &Camera, origin: Pos2) {
    let sc = scene(lm);
    let yellow = Color32::from_rgb(255, 220, 60);
    for (i, w) in lm.doc.lights.windows.iter().enumerate() {
        let s = Sel::Window(i);
        draw_window(painter, w, &lm.doc.lights.sky, ls.sel.contains(s), ls.sel.primary() == Some(s), cam, origin);
    }
    // The player's spot.
    let centre = screen(cam, origin, [lm.lit.player[0] * TILE + TILE / 2.0, lm.lit.player[1] * TILE + TILE / 2.0]);
    let pp = badge_pos(lm, cam, origin);
    painter.circle_stroke(centre, 3.0, Stroke::new(1.5f32, Color32::from_rgb(120, 170, 255)));
    let badge = Rect::from_center_size(pp, egui::vec2(16.0, 16.0));
    painter.rect_filled(badge, 4.0, Color32::from_rgba_unmultiplied(30, 60, 140, 220));
    painter.rect_stroke(badge, 4.0, Stroke::new(1.0f32, Color32::WHITE));
    painter.text(pp, egui::Align2::CENTER_CENTER, "P", egui::FontId::proportional(11.0), Color32::WHITE);
    for e in lights::all(&lm.doc) {
        let Some(p) = sc.pos(&e.light) else { continue };
        let pos = screen(cam, origin, p);
        let r = e.light.radius * TILE * cam.zoom;
        let col = gizmo_color(e.light.color);
        let i = match e.source {
            Source::File(i) => i,
            _ => {
                // Read-only: dashed reach and a hollow diamond.
                let pts: Vec<Pos2> = (0..=48).map(|k| polar(pos, k as f32 * 7.5, r)).collect();
                painter.extend(Shape::dashed_line(&pts, Stroke::new(1.0f32, col.gamma_multiply(0.8)), 5.0, 5.0));
                let d = 6.0;
                let diamond = vec![pos + egui::vec2(0.0, -d), pos + egui::vec2(d, 0.0), pos + egui::vec2(0.0, d), pos + egui::vec2(-d, 0.0)];
                painter.add(Shape::convex_polygon(diamond.clone(), Color32::from_black_alpha(140), Stroke::new(1.5f32, col)));
                continue;
            }
        };
        let sel = ls.sel.contains(Sel::Light(i));
        let primary = ls.sel.primary() == Some(Sel::Light(i));
        // The primary in full yellow with its handles, the rest of a
        // multi-selection in a paler yellow.
        let hi = if primary { yellow } else { SECONDARY };
        let ring = if sel { hi } else { col };
        match e.light.cone {
            Some(c) => {
                outlined_circle(painter, pos, r, ring.gamma_multiply(0.35), 1.0);
                let a0 = c.direction - c.spread / 2.0;
                let n = (c.spread / 5.0).ceil().max(2.0) as usize;
                let arc: Vec<Pos2> = (0..=n).map(|k| polar(pos, a0 + c.spread * k as f32 / n as f32, r)).collect();
                let mut wedge = vec![pos];
                wedge.extend(arc.iter().copied());
                wedge.push(pos);
                painter.add(Shape::line(wedge.clone(), Stroke::new(3.0f32, Color32::from_black_alpha(150))));
                painter.add(Shape::line(wedge, Stroke::new(1.5f32, ring)));
            }
            None => outlined_circle(painter, pos, r, ring, if sel { 1.5 } else { 1.0 }),
        }
        // Following lights: a line from what they follow when offset.
        if e.light.follow != Follow::None {
            if let Some(a) = sc.anchor(&e.light) {
                let a = screen(cam, origin, a);
                if a.distance(pos) > 2.0 {
                    outlined_line(painter, a, pos, col.gamma_multiply(0.7));
                }
            }
        }
        painter.circle_filled(pos, 6.5, Color32::from_black_alpha(190));
        painter.circle_filled(pos, 5.0, Color32::from_rgb(e.light.color[0], e.light.color[1], e.light.color[2]));
        painter.circle_stroke(pos, 6.5, Stroke::new(1.5f32, if sel { hi } else { Color32::WHITE }));
        let tag = match e.light.follow {
            Follow::None => None,
            Follow::Player => Some("P".to_string()),
            Follow::Event(id) => Some(format!("E{id}")),
        };
        if let Some(t) = tag {
            label(painter, pos + egui::vec2(8.0, -16.0), &t, Color32::WHITE);
        }
        if sel {
            painter.circle_stroke(pos, 9.5, Stroke::new(if primary { 2.5f32 } else { 1.5 }, hi));
            label(painter, pos + egui::vec2(10.0, 4.0), &e.light.id, hi);
        }
        if primary {
            if let Some(h) = handles(lm, i, cam, origin) {
                square_handle(painter, h.radius_h, yellow);
                if let Some(d) = h.dir_h {
                    outlined_line(painter, h.pos, d, yellow);
                    diamond_handle(painter, d, yellow);
                }
                for s in h.spread_h.into_iter().flatten() {
                    painter.circle_filled(s, 5.0, yellow);
                    painter.circle_stroke(s, 5.0, Stroke::new(1.0f32, Color32::BLACK));
                }
            }
        }
    }
}

/// The marquee being dragged, if any.
pub fn draw_marquee(painter: &egui::Painter, ls: &LightState, cam: &Camera, origin: Pos2) {
    let Some((a, b)) = ls.marquee else { return };
    let r = Rect::from_two_pos(screen(cam, origin, a), screen(cam, origin, b));
    painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(255, 220, 60, 24));
    painter.rect_stroke(r, 0.0, Stroke::new(1.0f32, Color32::from_rgb(255, 220, 60)));
}

/// The status line text with the Lights tool when the pointer is off the map.
pub fn help() -> &'static str {
    "Lights: click to add the chosen light or window (Ctrl: lights on tile centres), drag to move (windows snap to tiles, Ctrl: free), drag the square/diamond/dots to resize/aim/widen. Ctrl/Shift+click: add to or take from the selection, Shift+drag: select in a box, Ctrl+A: all. Del, Ctrl+D, Ctrl+C/V, Esc."
}

/// Hover description for the status line.
pub fn hover_text(lm: &LoadedMap, cam: &Camera, origin: Pos2, p: Pos2) -> Option<String> {
    let sc = scene(lm);
    let light = lights::all(&lm.doc).into_iter().find_map(|e| {
        let q = screen(cam, origin, sc.pos(&e.light)?);
        (q.distance(p) <= HIT + 2.0).then(|| match e.source {
            Source::File(i) => format!("light {}: {}", i + 1, e.light.id),
            Source::Tag { event, .. } => format!("event {event:03}: <light> comment tag (edit it in the event's comment)"),
            Source::Rule { event, rule } => format!("event {event:03}: graphic rule {} (edit it in the map's lighting)", rule + 1),
        })
    });
    light.or_else(|| {
        let i = window_at(lm, cam, origin, p)?;
        let w = &lm.doc.lights.windows[i];
        Some(format!("window {}: {} ({} x {}, light reaches {} tiles)", i + 1, w.id, w.width, w.height, w.length))
    })
}

/// Centres the camera on map pixel `p` in a viewport of `size`.
pub fn center(cam: &mut Camera, p: [f32; 2], size: egui::Vec2) {
    cam.pan = [size.x / 2.0 - p[0] * cam.zoom, size.y / 2.0 - p[1] * cam.zoom];
}

// ---- keyboard commands

/// "light lantern" / "2 lights and a window": what `lights` lights and
/// `windows` windows are called in the log.
fn count_text(lights: usize, windows: usize) -> String {
    let one = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("a {what}")),
        n => Some(format!("{n} {what}s")),
    };
    [one(lights, "light"), one(windows, "window")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
}

/// Selects every light and window of the map.
pub fn select_all(lm: &LoadedMap, ls: &mut LightState) -> String {
    let f = &lm.doc.lights;
    ls.sel.set_all((0..f.lights.len()).map(Sel::Light).chain((0..f.windows.len()).map(Sel::Window)));
    if ls.sel.is_empty() {
        "No lights or windows to select".into()
    } else {
        format!("Selected {}", count_text(f.lights.len(), f.windows.len()))
    }
}

/// Deletes the selection, as one undo step.
pub fn delete(lm: &mut LoadedMap, ls: &mut LightState) -> Option<String> {
    fix_selection(lm, ls);
    let (lights, windows) = (ls.sel.lights(), ls.sel.windows());
    let one = (ls.sel.len() == 1).then(|| ls.sel.primary()).flatten();
    if one.is_none() && lights.is_empty() && windows.is_empty() {
        return None;
    }
    let msg = match one {
        Some(Sel::Light(i)) => format!("Deleted light {}", lm.doc.lights.lights[i].id),
        Some(Sel::Window(i)) => format!("Deleted window {}", lm.doc.lights.windows[i].id),
        None => format!("Deleted {}", count_text(lights.len(), windows.len())),
    };
    lm.doc.edit_lights(None, |f| {
        for &i in lights.iter().rev() {
            f.lights.remove(i);
        }
        for &i in windows.iter().rev() {
            f.windows.remove(i);
        }
    });
    ls.sel.clear();
    Some(msg)
}

fn prefix<'a>(id: &'a str, fallback: &'a str) -> &'a str {
    let p = id.trim_end_matches(|c: char| c.is_ascii_digit());
    if p.is_empty() {
        fallback
    } else {
        p
    }
}

/// Adds `l` as a new light (with a fresh id) and selects it.
fn add(lm: &mut LoadedMap, ls: &mut LightState, mut l: LightDef) -> usize {
    l.id = lights::new_id(&lm.doc.lights, prefix(&l.id, "light"));
    let i = lm.doc.lights.lights.len();
    lm.doc.edit_lights(None, |f| f.lights.push(l));
    ls.sel.set(Some(Sel::Light(i)));
    i
}

/// Adds `w` as a new window and selects it; its id is kept unless empty or taken.
fn add_window(lm: &mut LoadedMap, ls: &mut LightState, mut w: WindowDef) -> usize {
    if w.id.is_empty() || lm.doc.lights.windows.iter().any(|o| o.id == w.id) {
        w.id = lights::new_window_id(&lm.doc.lights, prefix(&w.id, "window"));
    }
    let i = lm.doc.lights.windows.len();
    lm.doc.edit_lights(None, |f| f.windows.push(w));
    ls.sel.set(Some(Sel::Window(i)));
    i
}

/// Adds copies of `items` to `f` (fresh ids), each moved `by` from where
/// it was; returns what the copies are, the first item's first.
fn add_copies(f: &mut LightFile, items: Vec<Clip>, by: impl Fn(&mut Clip)) -> Vec<Sel> {
    let mut out = Vec::new();
    for mut c in items {
        by(&mut c);
        match c {
            Clip::Light(mut l) => {
                l.id = lights::new_id(f, prefix(&l.id, "light"));
                out.push(Sel::Light(f.lights.len()));
                f.lights.push(l);
            }
            Clip::Window(mut w) => {
                if w.id.is_empty() || f.windows.iter().any(|o| o.id == w.id) {
                    w.id = lights::new_window_id(f, prefix(&w.id, "window"));
                }
                out.push(Sel::Window(f.windows.len()));
                f.windows.push(w);
            }
            Clip::Group(_) => {}
        }
    }
    out
}

/// The selection as clips, the primary first.
fn clips(lm: &LoadedMap, ls: &LightState) -> Vec<Clip> {
    let f = &lm.doc.lights;
    ls.sel
        .iter()
        .filter_map(|s| match s {
            Sel::Light(i) => f.lights.get(i).cloned().map(Clip::Light),
            Sel::Window(i) => f.windows.get(i).cloned().map(Clip::Window),
        })
        .collect()
}

/// Duplicates the selection beside itself (one undo step) and selects the copies.
pub fn duplicate(lm: &mut LoadedMap, ls: &mut LightState) -> Option<String> {
    fix_selection(lm, ls);
    let items = clips(lm, ls);
    if items.is_empty() {
        return None;
    }
    let mut f = lm.doc.lights.clone();
    let new = add_copies(&mut f, items, |c| match c {
        Clip::Light(l) if l.follow == Follow::None => l.x += 1.0,
        Clip::Light(l) => l.offset[0] += 16.0,
        Clip::Window(w) => {
            w.x += w.width.ceil().max(1.0);
            w.id.clear();
        }
        Clip::Group(_) => {}
    });
    let msg = match new[..] {
        [Sel::Light(i)] => format!("Duplicated light as {}", f.lights[i].id),
        [Sel::Window(i)] => format!("Duplicated window as {}", f.windows[i].id),
        _ => format!("Duplicated {}", count_text(ls.sel.lights().len(), ls.sel.windows().len())),
    };
    lm.doc.set_lights(f, None);
    ls.sel.set_all(new);
    Some(msg)
}

pub fn copy(lm: &LoadedMap, ls: &mut LightState) -> Option<String> {
    let mut items = clips(lm, ls);
    let (clip, msg) = match items.len() {
        0 => return None,
        1 => match items.pop()? {
            Clip::Light(l) => {
                let msg = format!("Copied light {}", l.id);
                (Clip::Light(l), msg)
            }
            Clip::Window(w) => {
                let msg = format!("Copied window {}", w.id);
                (Clip::Window(w), msg)
            }
            Clip::Group(_) => return None,
        },
        _ => {
            let msg = format!("Copied {}", count_text(ls.sel.lights().len(), ls.sel.windows().len()));
            (Clip::Group(items), msg)
        }
    };
    ls.clip = Some(clip);
    Some(msg)
}

/// Pastes the copied light or window under the pointer (or where it was,
/// moved a tile when that spot is taken). A copied group keeps its layout,
/// its first item under the pointer (moved by whole tiles, so windows stay
/// on the grid), or a tile to the right.
pub fn paste(lm: &mut LoadedMap, ls: &mut LightState) -> Option<String> {
    match ls.clip.clone()? {
        Clip::Light(l) => Some(paste_light(lm, ls, l)),
        Clip::Window(mut w) => {
            match ls.hover {
                Some(m) => {
                    w.x = (m[0] / TILE).floor();
                    w.y = (m[1] / TILE).floor();
                }
                None => {
                    if lm.doc.lights.windows.iter().any(|o| o.x == w.x && o.y == w.y) {
                        w.x += w.width.ceil().max(1.0);
                    }
                }
            }
            let i = add_window(lm, ls, w);
            Some(format!("Pasted window {}", lm.doc.lights.windows[i].id))
        }
        Clip::Group(items) => {
            let first = match items.first()? {
                Clip::Light(l) => [l.x, l.y],
                Clip::Window(w) => [w.x, w.y],
                Clip::Group(_) => return None,
            };
            let by = match ls.hover {
                Some(m) => [(m[0] / TILE - 0.5 - first[0]).round(), (m[1] / TILE - 0.5 - first[1]).round()],
                None => [1.0, 0.0],
            };
            let n = items.len();
            let mut f = lm.doc.lights.clone();
            let new = add_copies(&mut f, items, |c| match c {
                Clip::Light(l) if l.follow == Follow::None => {
                    l.x += by[0];
                    l.y += by[1];
                }
                Clip::Light(l) => {
                    if let Follow::Event(id) = l.follow {
                        if lm.doc.event(id).is_none() {
                            l.follow = Follow::None;
                        }
                    }
                }
                Clip::Window(w) => {
                    w.x += by[0];
                    w.y += by[1];
                }
                Clip::Group(_) => {}
            });
            lm.doc.set_lights(f, None);
            ls.sel.set_all(new);
            Some(format!("Pasted {n} lights and windows"))
        }
    }
}

fn paste_light(lm: &mut LoadedMap, ls: &mut LightState, mut l: LightDef) -> String {
    if let Follow::Event(id) = l.follow {
        if lm.doc.event(id).is_none() {
            l.follow = Follow::None;
        }
    }
    match ls.hover {
        Some(m) if l.follow == Follow::None => {
            let (x, y) = tile_pos(m, false);
            l.x = x;
            l.y = y;
        }
        _ if l.follow == Follow::None => {
            if lm.doc.lights.lights.iter().any(|o| o.follow == Follow::None && o.x == l.x && o.y == l.y) {
                l.x += 1.0;
            }
        }
        _ => {}
    }
    let i = add(lm, ls, l);
    format!("Pasted light {}", lm.doc.lights.lights[i].id)
}

/// Adds a lantern that follows the player.
pub fn add_lantern(lm: &mut LoadedMap, ls: &mut LightState) -> String {
    // The player carries it: no lantern graphic is drawn at their feet.
    let l = LightDef { id: "lantern".into(), follow: Follow::Player, offset: [0.0, -6.0], sprite: None, ..Preset::Lantern.light() };
    let i = add(lm, ls, l);
    format!("Added {} following the player", lm.doc.lights.lights[i].id)
}

// ---- toolbar and view toggle

/// The Lighting preview checkbox.
pub fn view_toggle(ui: &mut Ui, lm: &LoadedMap, opts: &mut ViewOptions) {
    let mut on = preview_on(lm, opts);
    if ui.checkbox(&mut on, "Lighting").on_hover_text("Preview the map's lighting as the game shows it").changed() {
        opts.lighting = Some(on);
    }
    // One line here; the whole message is in the hover and the map's Lighting section.
    if let Some(e) = &lm.lit.file_error {
        let short = e.lines().next().unwrap_or_default();
        ui.colored_label(ui.visuals().error_fg_color, format!("{short}; the map is shown unlit")).on_hover_text(e);
    }
}

/// A red line saying the map's light file could not be used, if so.
pub fn file_error(ui: &mut Ui, lm: &LoadedMap) {
    if let Some(e) = &lm.lit.file_error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
}

/// Toolbar items of the Lights tool. Returns lines for the log.
pub fn tool_bar(ui: &mut Ui, ls: &mut LightState, lm: Option<&mut LoadedMap>) -> Vec<String> {
    let mut log = Vec::new();
    ui.label("Add");
    egui::ComboBox::from_id_salt("light-preset").selected_text(ls.preset.label()).show_ui(ui, |ui| {
        for p in Preset::ALL {
            let r = ui.selectable_value(&mut ls.preset, p, p.label());
            if p == Preset::Window {
                r.on_hover_text("Click a wall tile: a window there lets the sky's light into the room");
            }
        }
    });
    if let Some(lm) = lm {
        ui.menu_button("Presets…", |ui| {
            if ui.button("Lantern following the player").clicked() {
                log.push(add_lantern(lm, ls));
                ui.close_menu();
            }
            ui.separator();
            for a in Ambient::ALL {
                if ui.button(a.label()).on_hover_text(a.hover()).clicked() {
                    lm.doc.edit_lights(None, |f| a.apply(f));
                    log.push(format!("Map {:03}: {}", lm.id, a.label()));
                    ui.close_menu();
                }
            }
            ui.separator();
            for p in SkyPreset::ALL {
                if ui.button(format!("Sky: {}", p.label())).clicked() {
                    lm.doc.edit_lights(None, |f| p.apply(&mut f.sky));
                    log.push(format!("Map {:03}: sky {}", lm.id, p.label()));
                    ui.close_menu();
                }
            }
        });
    }
    log
}

// ---- details

/// Collects which setting a widget changed, for the undo step.
#[derive(Default)]
struct Ed {
    /// Setting name, and whether repeated changes merge (drags, typing).
    key: Option<(&'static str, bool)>,
}

impl Ed {
    fn on(&mut self, r: &egui::Response, key: &'static str, merge: bool) {
        if r.changed() {
            self.key = Some((key, merge));
        }
    }
}

/// What the settings editor needs from the app.
pub struct Env<'a> {
    pub cx: Ctx<'a>,
    /// Shown name of an event name (translated when that is on).
    pub name_of: &'a dyn Fn(&str) -> String,
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.horizontal(add);
    ui.end_row();
}

/// Sliders as wide as the panel allows next to their labels and values.
fn fit_sliders(ui: &mut Ui) {
    ui.spacing_mut().slider_width = (ui.available_width() - 245.0).clamp(60.0, 200.0);
}

/// Sliders for a grid with short labels (`room` = label column plus value box).
fn fit_sliders_in(ui: &mut Ui, room: f32) {
    ui.spacing_mut().slider_width = (ui.available_width() - room).clamp(40.0, 200.0);
}

/// Editing several lights or windows at once: which settings differ among
/// them (they show the primary's value, marked "mixed").
#[derive(Default)]
struct Multi {
    on: bool,
    mixed: std::collections::BTreeSet<&'static str>,
}

impl Multi {
    fn is(&self, key: &str) -> bool {
        self.mixed.contains(key)
    }

    /// A weak "mixed" after a row's widgets when `key` differs.
    fn hint(&self, ui: &mut Ui, keys: &[&str]) {
        if keys.iter().any(|k| self.is(k)) {
            ui.weak("mixed").on_hover_text("The selected differ here (the primary's value is shown); a change sets it on all of them");
        }
    }
}

/// The "Shadows" row: the map default, on or off.
fn shadows_row(ui: &mut Ui, id: egui::Id, shadows: &mut Option<bool>, default_shadows: bool, ed: &mut Ed, m: &Multi) {
    row(ui, "Shadows", |ui| {
        let word = |b: bool| if b { "on" } else { "off" };
        let text = |s: Option<bool>| match s {
            None => format!("Map default ({})", word(default_shadows)),
            Some(b) => word(b).to_string(),
        };
        let mut s = *shadows;
        egui::ComboBox::from_id_salt(id).selected_text(text(s)).show_ui(ui, |ui| {
            for v in [None, Some(true), Some(false)] {
                ui.selectable_value(&mut s, v, text(v));
            }
        });
        if s != *shadows {
            *shadows = s;
            ed.key = Some(("shadows", false));
        }
        m.hint(ui, &["shadows"]);
    });
}

/// The "Switch" row: always on, or only while a game switch is ON.
fn switch_row(ui: &mut Ui, salt: &str, switch: &mut Option<u32>, env: &Env, ed: &mut Ed, m: &Multi) {
    row(ui, "Switch", |ui| {
        let mut on = switch.is_some();
        if ui.checkbox(&mut on, "only while ON").changed() {
            *switch = on.then_some(1);
            ed.key = Some(("switch", false));
        }
        if let Some(s) = *switch {
            let list = env.cx.db.list(Kind::Switch);
            let items: Vec<(String, Option<String>)> = list
                .iter()
                .map(|(k, n)| {
                    let t = env.cx.text(n);
                    let hover = (t != *n).then(|| n.clone());
                    (format!("{k:04}: {t}"), hover)
                })
                .collect();
            let cur = list.iter().position(|(k, _)| *k == s as i64);
            let shown = cur.map_or(format!("{s:04}: (none)"), |c| items[c].0.clone());
            let mut v = s;
            if ui.add(egui::DragValue::new(&mut v).range(1..=9999)).changed() && v != s {
                *switch = Some(v);
                ed.key = Some(("switch-id", true));
            }
            if let Some(k) = search_popup(ui, egui::Id::new(("light-switch", salt)), &shown, &items, cur) {
                *switch = Some(list[k].0.max(1) as u32);
                ed.key = Some(("switch", false));
            }
        }
        m.hint(ui, &["switch"]);
    });
}

/// Editors for every setting of a light. `positioned` lights have x, y and
/// follow (`[[graphic]]` rules do not). `default_shadows` is the map's.
/// With `m.on` (several lights) the id and position are left out.
#[allow(clippy::too_many_arguments)]
fn settings(ui: &mut Ui, salt: &str, l: &mut LightDef, positioned: bool, default_shadows: bool, events: &[crate::rpg::Event], env: &Env, ed: &mut Ed, m: &Multi) {
    fit_sliders(ui);
    egui::Grid::new(("light-settings", salt)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        if positioned {
            if !m.on {
                row(ui, "Id", |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut l.id).desired_width(150.0));
                    ed.on(&r, "id", true);
                });
            }
            row(ui, "Follow", |ui| {
                let mut items: Vec<(String, Option<String>)> = vec![("None (fixed position)".into(), None), ("Player".into(), None)];
                items.extend(events.iter().map(|e| (format!("{:03}: {}", e.id, (env.name_of)(&e.name)), None)));
                let cur = match l.follow {
                    Follow::None => Some(0),
                    Follow::Player => Some(1),
                    Follow::Event(id) => events.iter().position(|e| e.id == id).map(|k| k + 2),
                };
                let shown = match (cur, l.follow) {
                    (Some(k), _) => items[k].0.clone(),
                    (None, Follow::Event(id)) => format!("{id:03}: (no such event)"),
                    _ => String::new(),
                };
                if let Some(k) = search_popup(ui, egui::Id::new(("light-follow", salt)), &shown, &items, cur) {
                    l.follow = match k {
                        0 => Follow::None,
                        1 => Follow::Player,
                        k => Follow::Event(events[k - 2].id),
                    };
                    ed.key = Some(("follow", false));
                }
                m.hint(ui, &["follow"]);
            });
            if l.follow == Follow::None && !m.on {
                row(ui, "Position", |ui| {
                    let r = ui.add(egui::DragValue::new(&mut l.x).speed(0.05).fixed_decimals(2).prefix("x "));
                    ed.on(&r, "pos", true);
                    let r = ui.add(egui::DragValue::new(&mut l.y).speed(0.05).fixed_decimals(2).prefix("y "));
                    ed.on(&r, "pos", true);
                    ui.weak("tiles");
                });
            }
        }
        row(ui, "Offset", |ui| {
            let r = ui.add(egui::DragValue::new(&mut l.offset[0]).speed(0.5).prefix("x "));
            ed.on(&r, "offset-x", true);
            let r = ui.add(egui::DragValue::new(&mut l.offset[1]).speed(0.5).prefix("y "));
            ed.on(&r, "offset-y", true);
            ui.weak("px");
            m.hint(ui, &["offset-x", "offset-y"]);
        });
        row(ui, "Colour", |ui| {
            let r = egui::color_picker::color_edit_button_srgb(ui, &mut l.color);
            ed.on(&r, "color", true);
            if m.is("color") {
                m.hint(ui, &["color"]);
            } else {
                ui.monospace(rgx_core::lights::hex(l.color));
            }
        });
        row(ui, "Radius", |ui| {
            let r = ui.add(egui::Slider::new(&mut l.radius, 0.25..=20.0).suffix(" tiles").max_decimals(2));
            ed.on(&r, "radius", true);
            m.hint(ui, &["radius"]);
        });
        row(ui, "Intensity", |ui| {
            let r = ui.add(egui::Slider::new(&mut l.intensity, 0.0..=3.0).max_decimals(2));
            ed.on(&r, "intensity", true);
            m.hint(ui, &["intensity"]);
        });
        row(ui, "Height", |ui| {
            let r = ui.add(egui::Slider::new(&mut l.height, 0.25..=4.0).suffix(" tiles").max_decimals(2))
                .on_hover_text("Height of the source above the floor: low lights rake across surfaces, high ones light flatly");
            ed.on(&r, "height", true);
            m.hint(ui, &["height"]);
        });
        row(ui, "Falloff", |ui| {
            let r = ui.add(egui::Slider::new(&mut l.falloff, 0.1..=5.0).logarithmic(true).max_decimals(2))
                .on_hover_text("1 smooth, higher is tighter around the centre, lower is flatter");
            ed.on(&r, "falloff", true);
            m.hint(ui, &["falloff"]);
        });
        row(ui, "Flicker", |ui| {
            let r = ui.add(egui::Slider::new(&mut l.flicker, 0.0..=1.0).max_decimals(2)).on_hover_text("Fire-like unsteadiness");
            ed.on(&r, "flicker", true);
            m.hint(ui, &["flicker"]);
        });
        row(ui, "Pulse", |ui| {
            let r = ui.add(egui::Slider::new(&mut l.pulse, 0.0..=1.0).max_decimals(2)).on_hover_text("Slow breathing of brightness");
            ed.on(&r, "pulse", true);
            m.hint(ui, &["pulse"]);
        });
        row(ui, "Pulse period", |ui| {
            let r = ui.add_enabled(l.pulse > 0.0 || m.is("pulse"), egui::Slider::new(&mut l.pulse_period, 10.0..=600.0).suffix(" frames").max_decimals(0));
            ed.on(&r, "pulse_period", true);
            m.hint(ui, &["pulse_period"]);
        });
        row(ui, "Cone", |ui| {
            let mut on = l.cone.is_some();
            if ui.checkbox(&mut on, "spotlight").changed() {
                l.cone = on.then_some(Cone { direction: 90.0, spread: 60.0, softness: 15.0 });
                ed.key = Some(("cone", false));
            }
            m.hint(ui, &["cone"]);
        });
        if let Some(c) = &mut l.cone {
            row(ui, "  Direction", |ui| {
                let r = ui.add(egui::Slider::new(&mut c.direction, 0.0..=360.0).suffix("°").max_decimals(0))
                    .on_hover_text("0 right, 90 down, 180 left, 270 up");
                ed.on(&r, "cone-direction", true);
                m.hint(ui, &["cone-direction"]);
            });
            row(ui, "  Spread", |ui| {
                let r = ui.add(egui::Slider::new(&mut c.spread, 1.0..=360.0).suffix("°").max_decimals(0));
                ed.on(&r, "cone-spread", true);
                m.hint(ui, &["cone-spread"]);
            });
            row(ui, "  Softness", |ui| {
                let r = ui.add(egui::Slider::new(&mut c.softness, 0.0..=90.0).suffix("°").max_decimals(0));
                ed.on(&r, "cone-softness", true);
                m.hint(ui, &["cone-softness"]);
            });
        }
        shadows_row(ui, egui::Id::new(("light-shadows", salt)), &mut l.shadows, default_shadows, ed, m);
        row(ui, "Source size", |ui| {
            let on = l.shadows.unwrap_or(default_shadows) || m.is("shadows");
            let r = ui.add_enabled(on, egui::Slider::new(&mut l.size, 0.0..=2.0).suffix(" tiles").max_decimals(2))
                .on_hover_text("Larger sources give softer shadow edges");
            ed.on(&r, "size", true);
            m.hint(ui, &["size"]);
        });
        switch_row(ui, salt, &mut l.switch, env, ed, m);
    });
}

/// Applies the edits `ed` collected (`prefix` names the edited thing for merging).
fn commit(lm: &mut LoadedMap, ed: Ed, prefix: String, after: LightFile) {
    if let Some((key, merge)) = ed.key {
        lm.doc.set_lights(after, merge.then(|| format!("{prefix}:{key}")));
    }
}

const DIRECTIONS: [(u32, &str); 4] = [(2, "down"), (4, "left"), (6, "right"), (8, "up")];

/// The "Visible source" section of a light: the graphic drawn at it.
/// `others` are the other selected lights the graphic picker also sets.
#[allow(clippy::too_many_arguments)]
fn source_section(ui: &mut Ui, lm_id: u32, i: usize, l: &mut LightDef, visible: bool, picker: &mut Option<graphic::Picker>, ed: &mut Ed, m: &Multi, others: &[usize]) {
    ui.horizontal(|ui| {
        ui.strong("Visible source").on_hover_text("What the player sees the light coming from: every light needs one");
        m.hint(ui, &["sprite"]);
    });
    ui.horizontal_wrapped(|ui| {
        if ui.selectable_label(l.sprite.is_none() && !m.is("sprite"), "None").on_hover_text("Draw nothing at the light").clicked() && (l.sprite.is_some() || m.is("sprite")) {
            l.sprite = None;
            ed.key = Some(("sprite", false));
        }
        let flame = lights::torch_flame();
        let is_flame = l.sprite.as_ref().is_some_and(|s| s.name == flame.name && s.index == flame.index) && !m.is("sprite");
        if ui.selectable_label(is_flame, "Wall torch").on_hover_text("A burning torch in an iron sconce on the wall (!WallTorch)").clicked() && !is_flame {
            l.sprite = Some(flame);
            ed.key = Some(("sprite", false));
        }
        if ui.button("Graphic…").on_hover_text("Choose a character cell to draw at the light").clicked() {
            let mut p = graphic::Picker::for_fixture(lm_id, i, l.sprite.as_ref());
            p.also = others.to_vec();
            *picker = Some(p);
        }
    });
    if !visible {
        let text = if m.on { "⚠ Some of these have no visible source" } else { "⚠ No visible source: add one, or attach this light to something that glows" };
        ui.colored_label(ui.visuals().warn_fg_color, text);
    }
    let Some(s) = &mut l.sprite else { return };
    egui::Grid::new(("light-sprite", lm_id, i)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        row(ui, "Sheet", |ui| {
            ui.monospace(&s.name);
        });
        row(ui, "Index", |ui| {
            let single = crate::rpg::is_single_character(&s.name);
            let r = ui.add_enabled(!single, egui::DragValue::new(&mut s.index).range(0..=7)).on_hover_text("Which of the eight characters in the sheet");
            ed.on(&r, "sprite-index", true);
            m.hint(ui, &["sprite-index"]);
        });
        row(ui, "Direction", |ui| {
            let name = |d: u32| DIRECTIONS.iter().find(|x| x.0 == d).map_or("?", |x| x.1);
            let mut d = s.direction;
            egui::ComboBox::from_id_salt(("light-sprite-dir", lm_id, i)).selected_text(name(d)).show_ui(ui, |ui| {
                for (v, n) in DIRECTIONS {
                    ui.selectable_value(&mut d, v, n);
                }
            });
            if d != s.direction {
                s.direction = d;
                ed.key = Some(("sprite-dir", false));
            }
            m.hint(ui, &["sprite-dir"]);
        });
        row(ui, "Animate", |ui| {
            let r = ui.checkbox(&mut s.animate, "cycle the three patterns").on_hover_text("For flames; off shows the middle pattern");
            if r.changed() {
                ed.key = Some(("sprite-animate", false));
            }
            m.hint(ui, &["sprite-animate"]);
        });
    });
    if m.on && m.is("sprite") {
        ui.weak("Index, direction and animation change only the selected lights that already show a graphic.");
    }
}

/// Sets the visible source of lights `lights` to a character cell (from
/// the graphic picker), as one undo step.
pub fn apply_fixture_graphic(doc: &mut crate::doc::MapDoc, lights: &[usize], name: &str, index: u32, direction: u32) {
    doc.edit_lights(None, |f| {
        for &i in lights {
            if let Some(l) = f.lights.get_mut(i) {
                let animate = l.sprite.as_ref().map_or(name.starts_with('!'), |s| s.animate);
                l.sprite = Some(Fixture { name: name.to_string(), index, direction, animate });
            }
        }
    });
}

/// The selection's Details. Returns false when nothing is selected.
pub fn light_details(ui: &mut Ui, lm: &mut LoadedMap, ls: &mut LightState, env: &Env, picker: &mut Option<graphic::Picker>) -> bool {
    fix_selection(lm, ls);
    let i = match ls.sel.primary() {
        None => return false,
        Some(_) if ls.sel.len() > 1 => {
            multi_details(ui, lm, ls, env, picker);
            return true;
        }
        Some(Sel::Window(i)) => {
            window_details(ui, lm, ls, env, i);
            return true;
        }
        Some(Sel::Light(i)) => i,
    };
    let mut f = lm.doc.lights.clone();
    ui.horizontal(|ui| {
        ui.heading(format!("Light {}", i + 1));
        ui.weak(format!("map {:03}", lm.id));
    });
    selection_buttons(ui, lm, ls);
    if ls.sel.primary() != Some(Sel::Light(i)) || ls.sel.len() != 1 {
        return true;
    }
    ui.separator();
    let mut ed = Ed::default();
    let events = lm.doc.map.events.clone();
    let single = Multi::default();
    settings(ui, &format!("{}:{i}", lm.id), &mut f.lights[i], true, f.shadows, &events, env, &mut ed, &single);
    if f.lights[i].follow == Follow::Player {
        ui.weak("Shown at the player spot (the P badge); drag it to preview elsewhere.");
    }
    ui.separator();
    let visible = lights::has_visible_source(&lm.doc, &f.lights[i]);
    source_section(ui, lm.id, i, &mut f.lights[i], visible, picker, &mut ed, &single, &[]);
    commit(lm, ed, format!("light:{i}"), f);
    if ui.input(|i| i.pointer.any_released()) {
        lm.doc.seal_lights();
    }
    true
}

/// Sets what `ed` says was changed on the representative light `rep` (as
/// edited, `l`) on every light in `all`. Returns the merge prefix.
fn spread_light(f: &mut LightFile, rep: usize, l: LightDef, all: &[usize], key: &str) -> String {
    f.lights[rep] = l;
    lightsel::apply_light_key(f, rep, all, key);
    format!("lights:{all:?}")
}

fn spread_window(f: &mut LightFile, rep: usize, w: WindowDef, all: &[usize], key: &str) -> String {
    f.windows[rep] = w;
    lightsel::apply_window_key(f, rep, all, key);
    format!("windows:{all:?}")
}

/// Details of several selected lights and windows: their shared settings,
/// each change set on all of them as one undo step.
fn multi_details(ui: &mut Ui, lm: &mut LoadedMap, ls: &mut LightState, env: &Env, picker: &mut Option<graphic::Picker>) {
    let (li, wi) = (ls.sel.lights(), ls.sel.windows());
    ui.horizontal(|ui| {
        ui.heading(format!("{} selected", count_text(li.len(), wi.len())));
        ui.weak(format!("map {:03}", lm.id));
    });
    selection_buttons(ui, lm, ls);
    if !li.is_empty() && !wi.is_empty() {
        ui.horizontal(|ui| {
            if ui.button("Only the lights").clicked() {
                ls.sel.set_all(li.iter().map(|&i| Sel::Light(i)));
            }
            if ui.button("Only the windows").clicked() {
                ls.sel.set_all(wi.iter().map(|&i| Sel::Window(i)));
            }
        });
    }
    if ls.sel.lights() != li || ls.sel.windows() != wi {
        return;
    }
    ui.weak("Values shown are the primary's; \"mixed\" marks settings that differ. A change sets it on all of them.");
    let mut f = lm.doc.lights.clone();
    let mut ed = Ed::default();
    let mut what = String::new();
    if !li.is_empty() {
        ui.separator();
        let rep = match ls.sel.primary() {
            Some(Sel::Light(i)) => i,
            _ => li[0],
        };
        if !wi.is_empty() {
            ui.strong(format!("Lights ({})", li.len()));
        }
        let m = Multi { on: true, mixed: lightsel::mixed_light_keys(&li.iter().map(|&i| &f.lights[i]).collect::<Vec<_>>()) };
        let events = lm.doc.map.events.clone();
        let mut l = f.lights[rep].clone();
        let mut led = Ed::default();
        settings(ui, &format!("{}:multi", lm.id), &mut l, true, f.shadows, &events, env, &mut led, &m);
        ui.separator();
        let visible = li.iter().all(|&i| lights::has_visible_source(&lm.doc, &f.lights[i]));
        let others: Vec<usize> = li.iter().copied().filter(|&i| i != rep).collect();
        source_section(ui, lm.id, rep, &mut l, visible, picker, &mut led, &m, &others);
        if let Some((key, _)) = led.key {
            what = spread_light(&mut f, rep, l, &li, key);
            ed = led;
        }
    }
    if !wi.is_empty() {
        ui.separator();
        let rep = match ls.sel.primary() {
            Some(Sel::Window(i)) => i,
            _ => wi[0],
        };
        if !li.is_empty() {
            ui.strong(format!("Windows ({})", wi.len()));
        }
        let m = Multi { on: true, mixed: lightsel::mixed_window_keys(&wi.iter().map(|&i| &f.windows[i]).collect::<Vec<_>>()) };
        let mut w = f.windows[rep].clone();
        let mut wed = Ed::default();
        window_settings(ui, &format!("{}:multi-window", lm.id), &mut w, &f.sky, f.shadows, env, &mut wed, &m);
        if let Some((key, _)) = wed.key {
            what = spread_window(&mut f, rep, w, &wi, key);
            ed = wed;
        }
    }
    commit(lm, ed, what, f);
    if ui.input(|i| i.pointer.any_released()) {
        lm.doc.seal_lights();
    }
}

fn selection_buttons(ui: &mut Ui, lm: &mut LoadedMap, ls: &mut LightState) {
    ui.horizontal(|ui| {
        if ui.button("Deselect").on_hover_text("Esc").clicked() {
            ls.sel.clear();
        }
        if ui.button("Duplicate").on_hover_text("Ctrl+D").clicked() {
            duplicate(lm, ls);
        }
        if ui.button("Delete").on_hover_text("Del").clicked() {
            delete(lm, ls);
        }
    });
}

fn style_label(s: WindowStyle) -> &'static str {
    match s {
        WindowStyle::None => "none = the map already shows a window here",
        s => s.name(),
    }
}

/// The selected window's Details.
fn window_details(ui: &mut Ui, lm: &mut LoadedMap, ls: &mut LightState, env: &Env, i: usize) {
    ui.horizontal(|ui| {
        ui.heading(format!("Window {}", i + 1));
        ui.weak(format!("map {:03}", lm.id));
    });
    selection_buttons(ui, lm, ls);
    if ls.sel.primary() != Some(Sel::Window(i)) || ls.sel.len() != 1 {
        return;
    }
    ui.separator();
    let mut f = lm.doc.lights.clone();
    let (sky, default_shadows) = (f.sky, f.shadows);
    let mut ed = Ed::default();
    let salt = format!("{}:window{i}", lm.id);
    window_settings(ui, &salt, &mut f.windows[i], &sky, default_shadows, env, &mut ed, &Multi::default());
    if sky.intensity <= 0.0 {
        ui.colored_label(ui.visuals().warn_fg_color, "⚠ The sky is off (intensity 0): no light comes through. Set a sky in the map's lighting.");
    }
    ui.weak("Drag the window to move it (Ctrl: off the tile grid), the square to set the length, the diamond to aim it.");
    commit(lm, ed, format!("window:{i}"), f);
    if ui.input(|i| i.pointer.any_released()) {
        lm.doc.seal_lights();
    }
}

/// Editors for a window's settings (without id and position when `m.on`).
#[allow(clippy::too_many_arguments)]
fn window_settings(ui: &mut Ui, salt: &str, w: &mut WindowDef, sky: &Sky, default_shadows: bool, env: &Env, ed: &mut Ed, m: &Multi) {
    fit_sliders(ui);
    egui::Grid::new(("window-settings", salt)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        if !m.on {
            row(ui, "Id", |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut w.id).desired_width(150.0));
                ed.on(&r, "id", true);
            });
            row(ui, "Position", |ui| {
                let r = ui.add(egui::DragValue::new(&mut w.x).speed(0.05).fixed_decimals(2).prefix("x "))
                    .on_hover_text("Tile of the window's bottom-left corner on the wall face");
                ed.on(&r, "pos", true);
                let r = ui.add(egui::DragValue::new(&mut w.y).speed(0.05).fixed_decimals(2).prefix("y "))
                    .on_hover_text("Tile of the window's bottom-left corner on the wall face");
                ed.on(&r, "pos", true);
                ui.weak("tiles");
            });
        }
        row(ui, "Size", |ui| {
            let r = ui.add(egui::DragValue::new(&mut w.width).speed(0.05).range(0.25..=16.0).fixed_decimals(2).prefix("w "));
            ed.on(&r, "width", true);
            let r = ui.add(egui::DragValue::new(&mut w.height).speed(0.05).range(0.25..=16.0).fixed_decimals(2).prefix("h "));
            ed.on(&r, "height", true);
            ui.weak("tiles");
            m.hint(ui, &["width", "height"]);
        });
        row(ui, "Style", |ui| {
            let mut s = w.style;
            egui::ComboBox::from_id_salt(("window-style", salt)).selected_text(style_label(s)).width(220.0).show_ui(ui, |ui| {
                for v in WindowStyle::ALL {
                    ui.selectable_value(&mut s, v, style_label(v));
                }
            });
            if s != w.style {
                w.style = s;
                ed.key = Some(("style", false));
            }
            m.hint(ui, &["style"]);
        });
        row(ui, "Drop", |ui| {
            let r = ui.add(egui::Slider::new(&mut w.drop, 0.0..=6.0).suffix(" tiles").max_decimals(2))
                .on_hover_text("Wall below the window: tiles from its bottom edge down to where the floor starts");
            ed.on(&r, "drop", true);
            m.hint(ui, &["drop"]);
        });
        row(ui, "Length", |ui| {
            let r = ui.add(egui::Slider::new(&mut w.length, 0.5..=20.0).suffix(" tiles").max_decimals(2))
                .on_hover_text("How far into the room the light reaches");
            ed.on(&r, "length", true);
            m.hint(ui, &["length"]);
        });
        row(ui, "Direction", |ui| {
            let mut own = w.direction.is_some();
            if ui.checkbox(&mut own, "own").on_hover_text(format!("Off: use sky direction ({:.0}°)", sky.direction)).changed() {
                w.direction = own.then_some(sky.direction);
                ed.key = Some(("direction-own", false));
            }
            match &mut w.direction {
                Some(d) => {
                    let r = ui.add(egui::Slider::new(d, 0.0..=360.0).suffix("°").max_decimals(0)).on_hover_text("Where the light travels: 90 straight down, less leans right, more leans left");
                    ed.on(&r, "direction", true);
                }
                None => {
                    ui.weak(format!("sky: {:.0}°", sky.direction)).on_hover_text("Uses the sky direction");
                }
            }
            m.hint(ui, &["direction"]);
        });
        row(ui, "Colour", |ui| {
            let mut own = w.color.is_some();
            if ui.checkbox(&mut own, "own").on_hover_text("Off: use sky colour").changed() {
                w.color = own.then_some(sky.color);
                ed.key = Some(("color-own", false));
            }
            match &mut w.color {
                Some(c) => {
                    let r = egui::color_picker::color_edit_button_srgb(ui, c);
                    ed.on(&r, "color", true);
                    if !m.is("color") {
                        ui.monospace(rgx_core::lights::hex(*c));
                    }
                }
                None => {
                    ui.weak(format!("sky: {}", rgx_core::lights::hex(sky.color))).on_hover_text("Uses the sky colour");
                }
            }
            m.hint(ui, &["color"]);
        });
        row(ui, "Intensity", |ui| {
            let r = ui.add(egui::Slider::new(&mut w.intensity, 0.0..=3.0).max_decimals(2)).on_hover_text("Multiplies the sky's intensity");
            ed.on(&r, "intensity", true);
            m.hint(ui, &["intensity"]);
        });
        shadows_row(ui, egui::Id::new(("window-shadows", salt)), &mut w.shadows, default_shadows, ed, m);
        switch_row(ui, salt, &mut w.switch, env, ed, m);
    });
}

/// Points a graphic rule (or a new one, `None`) at a character graphic.
pub fn apply_rule_graphic(doc: &mut crate::doc::MapDoc, rule: Option<usize>, name: &str, index: Option<u32>) {
    doc.edit_lights(None, |f| match rule.and_then(|r| f.graphics.get_mut(r)) {
        Some(g) => {
            g.name = name.to_string();
            g.index = index;
        }
        None => f.graphics.push(GraphicLight {
            name: name.to_string(),
            index,
            light: LightDef { id: String::new(), ..Preset::Torch.light() },
        }),
    });
}

/// A slider row with a one-line hover text.
fn slider_row(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, hover: &str, key: &'static str, ed: &mut Ed) {
    row(ui, label, |ui| {
        let r = ui.add(egui::Slider::new(v, range).max_decimals(2)).on_hover_text(hover);
        ed.on(&r, key, true);
    });
}

/// The map's sky: presets and settings.
fn sky_group(ui: &mut Ui, id: u32, s: &mut Sky, ed: &mut Ed) {
    fit_sliders_in(ui, 150.0);
    ui.horizontal_wrapped(|ui| {
        for p in SkyPreset::ALL {
            if ui.button(p.label()).clicked() {
                p.apply(s);
                ed.key = Some(("sky-preset", false));
            }
        }
    });
    egui::Grid::new(("map-sky", id)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        row(ui, "Colour", |ui| {
            let r = egui::color_picker::color_edit_button_srgb(ui, &mut s.color);
            ed.on(&r, "sky-color", true);
            ui.monospace(rgx_core::lights::hex(s.color));
        });
        slider_row(ui, "Intensity", &mut s.intensity, 0.0..=2.0, "How bright the sky is; 0 = no sky light at all (a moonless night, underground)", "sky-intensity", ed);
        row(ui, "Direction", |ui| {
            let r = ui.add(egui::Slider::new(&mut s.direction, 0.0..=360.0).suffix("°").max_decimals(0))
                .on_hover_text("Where sunlight travels on screen: 90 straight down, less leans right, more leans left");
            ed.on(&r, "sky-direction", true);
        });
    });
    if ui.checkbox(&mut s.outdoor, "Outdoor map (sun lights everything)").on_hover_text("The map is under the open sky: the sun or moon lights all of it").changed() {
        ed.key = Some(("sky-outdoor", false));
    }
    let r = ui.add_enabled(s.outdoor, egui::Checkbox::new(&mut s.shadows, "Sun casts shadows")).on_hover_text("Walls and characters throw long parallel shadows from the sun");
    if r.changed() {
        ed.key = Some(("sky-shadows", false));
    }
}

/// Layered fog lit by the map's lights.
fn fog_group(ui: &mut Ui, id: u32, f: &mut rgx_core::lights::Fog, ed: &mut Ed) {
    fit_sliders_in(ui, 150.0);
    ui.weak("Mist in the air, lit by the lights: it glows around lamps, darkens in shadow and shows window and sun beams. Density 0 is no fog.");
    egui::Grid::new(("map-fog", id)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        slider_row(ui, "Density", &mut f.density, 0.0..=1.0, "How thick the fog is; 0 = none", "fog-density", ed);
        row(ui, "Colour", |ui| {
            let r = egui::color_picker::color_edit_button_srgb(ui, &mut f.color);
            ed.on(&r, "fog-color", true);
            ui.monospace(rgx_core::lights::hex(f.color));
        });
        slider_row(ui, "Scale", &mut f.scale, 0.25..=4.0, "Size of the billows", "fog-scale", ed);
        slider_row(ui, "Speed", &mut f.speed, 0.0..=4.0, "How fast it drifts with the wind", "fog-speed", ed);
        slider_row(ui, "Height", &mut f.height, 0.0..=4.0, "How high the top layer hangs, in tiles", "fog-height", ed);
        slider_row(ui, "Glow", &mut f.glow, 0.0..=3.0, "How much light it catches from the lights", "fog-glow", ed);
    });
}

/// Wind, ground blending, clouds, motes and water glints. Each follows the
/// map (outdoor or not) until it is set here.
fn ambience_group(ui: &mut Ui, id: u32, f: &mut LightFile, ed: &mut Ed) {
    use rgx_core::lights::Motes;
    fit_sliders_in(ui, 150.0);
    let on = f.ambience.resolve(&f.sky);
    let a = &mut f.ambience;
    egui::Grid::new(("map-ambience", id)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        let mut wind = on.wind;
        slider_row(ui, "Wind", &mut wind, 0.0..=1.0, "How strongly foliage sways; 0 = still", "amb-wind", ed);
        if wind != on.wind {
            a.wind = Some(wind);
        }
        let mut clouds = on.clouds;
        slider_row(ui, "Clouds", &mut clouds, 0.0..=1.0, "Shadows of clouds drifting over sunlit ground", "amb-clouds", ed);
        if clouds != on.clouds {
            a.clouds = Some(clouds);
        }
        let mut leaves = on.leaves;
        slider_row(ui, "Leaves", &mut leaves, 0.0..=1.0, "Leaves falling from tree crowns", "amb-leaves", ed);
        if leaves != on.leaves {
            a.leaves = Some(leaves);
        }
        row(ui, "Motes", |ui| {
            let mut m = a.motes.unwrap_or(Motes::None);
            egui::ComboBox::from_id_salt(("motes", id)).selected_text(m.name()).show_ui(ui, |ui| {
                for v in [Motes::Auto, Motes::Pollen, Motes::Fireflies, Motes::None] {
                    ui.selectable_value(&mut m, v, v.name());
                }
            });
            if Some(m) != a.motes && !(a.motes.is_none() && m == Motes::None) {
                a.motes = Some(m);
                ed.key = Some(("amb-motes", false));
            }
        });
    });
    let mut blend = on.blend_ground;
    if ui.checkbox(&mut blend, "Blend ground tiles").on_hover_text("Soft, ragged borders between floor materials").changed() {
        a.blend_ground = Some(blend);
        ed.key = Some(("amb-blend", false));
    }
    let mut water = on.water;
    if ui.checkbox(&mut water, "Water glints").changed() {
        a.water = Some(water);
        ed.key = Some(("amb-water", false));
    }
    if ui.button("Follow the map").on_hover_text("Back to the defaults: on for outdoor maps, off indoors").clicked() {
        *a = Default::default();
        ed.key = Some(("amb-reset", false));
    }
}

/// Bounce, bloom and the colour grade.
fn rendering_group(ui: &mut Ui, id: u32, f: &mut LightFile, ed: &mut Ed) {
    fit_sliders_in(ui, 150.0);
    egui::Grid::new(("map-rendering", id)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
        slider_row(ui, "Bounce", &mut f.bounce, 0.0..=1.0, "Lit surfaces spill a little of their light onto what is around them", "bounce", ed);
        slider_row(ui, "Bloom", &mut f.bloom, 0.0..=1.0, "Soft halo around very bright pixels", "bloom", ed);
        slider_row(ui, "Relief", &mut f.relief, 0.0..=1.0, "Surface texture shows under raking light", "relief", ed);
        slider_row(ui, "Contact", &mut f.contact, 0.0..=1.0, "Contact shadows: darkens where floors meet walls", "contact", ed);
        row(ui, "Exposure", |ui| {
            let r = ui.add(egui::Slider::new(&mut f.exposure, 0.25..=4.0).logarithmic(true).max_decimals(2)).on_hover_text("Brightness multiplier for all light");
            ed.on(&r, "exposure", true);
        });
        slider_row(ui, "Saturation", &mut f.saturation, 0.0..=2.0, "Colour strength of the lit map; 1 leaves it unchanged", "saturation", ed);
        slider_row(ui, "Contrast", &mut f.contrast, 0.5..=1.5, "Contrast of the lit map; 1 leaves it unchanged", "contrast", ed);
    });
    if ui.checkbox(&mut f.character_shadows, "Characters cast shadows").on_hover_text("The player and events throw shadows from lights that cast shadows").changed() {
        ed.key = Some(("character_shadows", false));
    }
    if ui.button("Reset").on_hover_text("These rendering settings back to their defaults").clicked() {
        lights::reset_rendering(f);
        ed.key = Some(("rendering-reset", false));
    }
}

/// The map's lighting: settings, presets, graphic rules and the list of
/// lights and windows.
pub fn map_settings(ui: &mut Ui, lm: &mut LoadedMap, ls: &mut LightState, env: &Env, picker: &mut Option<graphic::Picker>, saves_to: &str) {
    fit_sliders(ui);
    file_error(ui, lm);
    let mut f = lm.doc.lights.clone();
    let mut ed = Ed::default();
    let mut what = "map".to_string();
    ui.weak("All light comes from sources: lights, windows and the sky. Event lights count with the event's first page; switches are ignored here.");
    ui.horizontal_wrapped(|ui| {
        for a in Ambient::ALL {
            if ui.button(a.label()).on_hover_text(a.hover()).clicked() {
                a.apply(&mut f);
                ed.key = Some(("preset", false));
            }
        }
    });
    egui::CollapsingHeader::new("Sky").id_salt(("map-sky-group", lm.id)).default_open(true).show(ui, |ui| {
        sky_group(ui, lm.id, &mut f.sky, &mut ed);
    });
    egui::CollapsingHeader::new("Shadows and glow").id_salt(("map-shadow-group", lm.id)).default_open(true).show(ui, |ui| {
        fit_sliders_in(ui, 160.0);
        egui::Grid::new(("map-lighting", lm.id)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
            row(ui, "Glow", |ui| {
                let r = ui.add(egui::Slider::new(&mut f.glow, 0.0..=1.5).max_decimals(2)).on_hover_text("Haze around bright lights");
                ed.on(&r, "glow", true);
            });
            row(ui, "Shadows", |ui| {
                let r = ui.checkbox(&mut f.shadows, "by default").on_hover_text("Whether lights cast shadows unless they say otherwise");
                if r.changed() {
                    ed.key = Some(("shadows", false));
                }
            });
            row(ui, "Occluders", |ui| {
                let mut o = f.occluders;
                egui::ComboBox::from_id_salt(("occluders", lm.id)).selected_text(o.name()).show_ui(ui, |ui| {
                    for v in [Occluders::Walls, Occluders::Impassable, Occluders::None] {
                        ui.selectable_value(&mut o, v, v.name());
                    }
                });
                if o != f.occluders {
                    f.occluders = o;
                    ed.key = Some(("occluders", false));
                }
            });
            row(ui, "Length", |ui| {
                let r = ui.add(egui::Slider::new(&mut f.shadow_length, 0.0..=1.5).max_decimals(2)).on_hover_text("How far shadows reach; 1 or more gives full line-of-sight shadows");
                ed.on(&r, "shadow_length", true);
            });
        });
    });
    egui::CollapsingHeader::new("Fog").id_salt(("map-fog-group", lm.id)).default_open(f.fog.on()).show(ui, |ui| {
        fog_group(ui, lm.id, &mut f.fog, &mut ed);
    });
    egui::CollapsingHeader::new("Ambience").id_salt(("map-ambience-group", lm.id)).show(ui, |ui| {
        ambience_group(ui, lm.id, &mut f, &mut ed);
    });
    egui::CollapsingHeader::new("Rendering").id_salt(("map-render-group", lm.id)).default_open(true).show(ui, |ui| {
        rendering_group(ui, lm.id, &mut f, &mut ed);
    });
    egui::CollapsingHeader::new("Advanced").id_salt(("map-advanced-group", lm.id)).show(ui, |ui| {
        ui.weak("The level of areas no source lights. Normally black with darkness 1 (lit only by sources), or darkness 0 to leave the map as drawn.");
        fit_sliders_in(ui, 160.0);
        egui::Grid::new(("map-ambient", lm.id)).num_columns(2).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
            row(ui, "Ambient colour", |ui| {
                let r = egui::color_picker::color_edit_button_srgb(ui, &mut f.ambient);
                ed.on(&r, "ambient", true);
                ui.monospace(rgx_core::lights::hex(f.ambient));
            });
            row(ui, "Darkness", |ui| {
                let r = ui.add(egui::Slider::new(&mut f.darkness, 0.0..=1.0).max_decimals(2)).on_hover_text("0 leaves the map as drawn, 1 is the ambient colour outside lights");
                ed.on(&r, "darkness", true);
            });
        });
    });

    ui.separator();
    let entries: Vec<(Entry, Option<[f32; 2]>)> = {
        let sc = scene(lm);
        lights::all(&lm.doc).into_iter().map(|e| {
            let p = sc.pos(&e.light);
            (e, p)
        }).collect()
    };
    ui.horizontal(|ui| {
        ui.strong(format!("Lights ({})", f.lights.len()));
        if ui.button("Add player lantern").clicked() {
            add_lantern(lm, ls);
            f = lm.doc.lights.clone();
        }
    });
    if entries.is_empty() {
        ui.weak("None. Choose the Lights tool and click the map to add one.");
    }
    // Ctrl/Shift+click in the lists adds to or takes from the selection.
    let toggle = ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift);
    for (e, pos) in &entries {
        let pos = *pos;
        let place = match e.light.follow {
            Follow::None => format!("({:.2}, {:.2})", e.light.x, e.light.y),
            Follow::Player => "follows the player".into(),
            Follow::Event(id) => format!("follows event {id:03}"),
        };
        match e.source {
            Source::File(i) => {
                let on = ls.sel.contains(Sel::Light(i));
                let warn = if lights::has_visible_source(&lm.doc, &e.light) { "" } else { "  ⚠" };
                let text = format!("{}. {}  {place}  r {}{warn}", i + 1, e.light.id, e.light.radius);
                let r = ui.selectable_label(on, text);
                let r = if warn.is_empty() { r } else { r.on_hover_text("No visible source") };
                if r.clicked() {
                    list_click(ls, Sel::Light(i), toggle);
                    if !toggle {
                        ls.center_on = pos;
                    }
                }
            }
            Source::Tag { .. } | Source::Rule { .. } => {
                let from = if matches!(e.source, Source::Tag { .. }) { "comment tag" } else { "graphic rule" };
                let r = ui.add(egui::Label::new(egui::RichText::new(format!("   {}  ({from}, read-only)", e.light.id)).weak()).sense(egui::Sense::click()));
                if r.clicked() {
                    ls.center_on = pos;
                }
            }
        }
    }
    ui.strong(format!("Windows ({})", f.windows.len()));
    if f.windows.is_empty() {
        ui.weak("None. Choose \"Window (in a wall)\" in the Lights tool and click a wall.");
    }
    for (i, w) in f.windows.iter().enumerate() {
        let on = ls.sel.contains(Sel::Window(i));
        let text = format!("{}. {}  ({}, {})  {} x {}  reach {}", i + 1, w.id, w.x, w.y, w.width, w.height, w.length);
        if ui.selectable_label(on, text).clicked() {
            list_click(ls, Sel::Window(i), toggle);
            if !toggle {
                let g = win_geom(w, &f.sky);
                ls.center_on = Some([(g.rect[0] + g.rect[2]) / 2.0, (g.rect[1] + g.rect[3]) / 2.0]);
            }
        }
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.strong(format!("Graphic rules ({})", f.graphics.len()));
        if ui.button("Add rule…").on_hover_text("Every event showing the chosen graphic gets a light").clicked() {
            *picker = Some(graphic::Picker::for_rule(lm.id, None, "", None));
        }
    });
    let mut remove = None;
    let events = lm.doc.map.events.clone();
    for (k, g) in f.graphics.iter_mut().enumerate() {
        let title = match g.index {
            Some(n) => format!("{}. {} [{}]", k + 1, g.name, n),
            None => format!("{}. {}", k + 1, g.name),
        };
        egui::CollapsingHeader::new(title).id_salt(("graphic-rule", lm.id, k)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Graphic…").clicked() {
                    *picker = Some(graphic::Picker::for_rule(lm.id, Some(k), &g.name, g.index));
                }
                if ui.button("Remove").clicked() {
                    remove = Some(k);
                }
            });
            ui.horizontal(|ui| {
                let mut any = g.index.is_none();
                if ui.checkbox(&mut any, "any character").on_hover_text("Off: only the character with this index in the sheet").changed() {
                    g.index = if any { None } else { Some(0) };
                    ed.key = Some(("rule-index", false));
                    what = format!("rule:{k}");
                }
                if let Some(n) = &mut g.index {
                    let r = ui.add(egui::DragValue::new(n).range(0..=7).prefix("index "));
                    if r.changed() {
                        ed.key = Some(("rule-index", true));
                        what = format!("rule:{k}");
                    }
                }
            });
            let mut red = Ed::default();
            settings(ui, &format!("{}:rule{k}", lm.id), &mut g.light, false, f.shadows, &events, env, &mut red, &Multi::default());
            if red.key.is_some() {
                ed = red;
                what = format!("rule:{k}");
            }
        });
    }
    if let Some(k) = remove {
        f.graphics.remove(k);
        ed.key = Some(("remove-rule", false));
    }
    commit(lm, ed, what, f);
    if ui.input(|i| i.pointer.any_released()) {
        lm.doc.seal_lights();
    }
    ui.separator();
    ui.weak(format!("Saves to {saves_to}"));
}

/// A click on a light or window in a list: only it, or (Ctrl/Shift) in or
/// out of the selection.
fn list_click(ls: &mut LightState, s: Sel, toggle: bool) {
    if toggle {
        ls.sel.toggle(s);
    } else {
        ls.sel.set(Some(s));
    }
}

// ---- script ops

/// `light select` / `window select`: these, or these too with `add`.
fn pick(ls: &mut LightState, items: Vec<Sel>, add: bool) -> String {
    if !add {
        ls.sel.clear();
    }
    for s in items {
        ls.sel.add(s);
    }
    match ls.sel.len() {
        0 => "Selected nothing".into(),
        _ => format!("Selected {}", count_text(ls.sel.lights().len(), ls.sel.windows().len())),
    }
}

/// Runs a `--script` light op. Returns a line for the log.
pub fn run(lm: &mut LoadedMap, ls: &mut LightState, opts: &mut ViewOptions, op: &LightOp) -> Result<String, String> {
    let n_of = |lm: &LoadedMap, n: usize| -> Result<usize, String> {
        n.checked_sub(1).filter(|&i| i < lm.doc.lights.lights.len()).ok_or(format!("no light {n} on map {:03}", lm.id))
    };
    let w_of = |lm: &LoadedMap, n: usize| -> Result<usize, String> {
        n.checked_sub(1).filter(|&i| i < lm.doc.lights.windows.len()).ok_or(format!("no window {n} on map {:03}", lm.id))
    };
    Ok(match op {
        LightOp::Add { at, preset } => {
            let p = preset.unwrap_or(ls.preset);
            if p == Preset::Window {
                let i = add_window(lm, ls, Preset::window(at.0, at.1));
                return Ok(format!("Added window {} ({})", i + 1, lm.doc.lights.windows[i].id));
            }
            let l = LightDef { id: p.name().into(), x: at.0, y: at.1, ..p.light() };
            let i = add(lm, ls, l);
            format!("Added light {} ({})", i + 1, lm.doc.lights.lights[i].id)
        }
        LightOp::Lantern => add_lantern(lm, ls),
        LightOp::Clear => {
            lm.doc.set_lights(LightFile::default(), None);
            ls.sel.clear();
            "Cleared the map's lighting".into()
        }
        LightOp::Move { n, to } => {
            let i = n_of(lm, *n)?;
            lm.doc.edit_lights(None, |f| {
                f.lights[i].x = to.0;
                f.lights[i].y = to.1;
            });
            format!("Moved light {n} to ({}, {})", to.0, to.1)
        }
        LightOp::Set { n, settings } => {
            let i = n_of(lm, *n)?;
            let mut l = lm.doc.lights.lights[i].clone();
            for (k, v) in settings {
                lights::set_key(&mut l, k, v)?;
            }
            lm.doc.edit_lights(None, |f| f.lights[i] = l);
            format!("Set light {n}")
        }
        LightOp::Delete(n) => {
            let i = n_of(lm, *n)?;
            lm.doc.edit_lights(None, |f| {
                f.lights.remove(i);
            });
            ls.sel.clear();
            format!("Deleted light {n}")
        }
        LightOp::Select { n, add } => {
            let items = match n {
                Some(n) => n.iter().map(|&n| n_of(lm, n).map(Sel::Light)).collect::<Result<Vec<_>, _>>()?,
                None => (0..lm.doc.lights.lights.len()).map(Sel::Light).collect(),
            };
            pick(ls, items, *add)
        }
        LightOp::Ambient(c) => {
            lm.doc.edit_lights(None, |f| f.ambient = *c);
            format!("Ambient {}", rgx_core::lights::hex(*c))
        }
        LightOp::AmbientPreset(a) => {
            lm.doc.edit_lights(None, |f| a.apply(f));
            a.label().to_string()
        }
        LightOp::Darkness(d) => {
            lm.doc.edit_lights(None, |f| f.darkness = d.clamp(0.0, 1.0));
            format!("Darkness {d}")
        }
        LightOp::Preview(on) => {
            opts.lighting = Some(*on);
            format!("Lighting preview {}", if *on { "on" } else { "off" })
        }
        LightOp::Player(at) => {
            lm.lit.player = [at.0, at.1];
            format!("Player preview spot ({}, {})", at.0, at.1)
        }
        LightOp::Map(settings) => {
            let mut f = lm.doc.lights.clone();
            for (k, v) in settings {
                lights::set_map_key(&mut f, k, v)?;
            }
            lm.doc.set_lights(f, None);
            "Set the map's lighting".into()
        }
        LightOp::WindowAdd { at, settings } => {
            let mut w = Preset::window(at.0, at.1);
            for (k, v) in settings {
                lights::set_window_key(&mut w, k, v)?;
            }
            let i = add_window(lm, ls, w);
            format!("Added window {} ({})", i + 1, lm.doc.lights.windows[i].id)
        }
        LightOp::WindowSet { n, settings } => {
            let i = w_of(lm, *n)?;
            let mut w = lm.doc.lights.windows[i].clone();
            for (k, v) in settings {
                lights::set_window_key(&mut w, k, v)?;
            }
            lm.doc.edit_lights(None, |f| f.windows[i] = w);
            format!("Set window {n}")
        }
        LightOp::WindowMove { n, to } => {
            let i = w_of(lm, *n)?;
            lm.doc.edit_lights(None, |f| {
                f.windows[i].x = to.0;
                f.windows[i].y = to.1;
            });
            format!("Moved window {n} to ({}, {})", to.0, to.1)
        }
        LightOp::WindowDelete(n) => {
            let i = w_of(lm, *n)?;
            lm.doc.edit_lights(None, |f| {
                f.windows.remove(i);
            });
            ls.sel.clear();
            format!("Deleted window {n}")
        }
        LightOp::WindowSelect { n, add } => {
            let items = match n {
                Some(n) => n.iter().map(|&n| w_of(lm, n).map(Sel::Window)).collect::<Result<Vec<_>, _>>()?,
                None => (0..lm.doc.lights.windows.len()).map(Sel::Window).collect(),
            };
            pick(ls, items, *add)
        }
        LightOp::Sky(settings) => {
            let mut s = lm.doc.lights.sky;
            for (k, v) in settings {
                lights::set_sky_key(&mut s, k, v)?;
            }
            lm.doc.edit_lights(None, |f| f.sky = s);
            "Set the sky".into()
        }
        LightOp::SkyPreset(p) => {
            lm.doc.edit_lights(None, |f| p.apply(&mut f.sky));
            format!("Sky: {}", p.label())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::synthetic_map;
    use crate::doc::MapDoc;

    fn loaded() -> LoadedMap {
        let doc = MapDoc::new(7, synthetic_map(), &mut Vec::new()).unwrap();
        LoadedMap::load(&egui::Context::default(), &rgx_core::vfs::Vfs::new(), doc, None, &mut Vec::new())
    }

    fn script(lm: &mut LoadedMap, ls: &mut LightState, text: &str) {
        let mut opts = ViewOptions::default();
        for op in crate::script::parse(text).unwrap() {
            let crate::script::Op::Light(l) = op else { panic!("not a light op") };
            run(lm, ls, &mut opts, &l).unwrap();
        }
    }

    #[test]
    fn positions_snap_to_tile_centres() {
        // Map pixel (48, 80) is the centre of tile (1, 2).
        assert_eq!(tile_pos([48.0, 80.0], false), (1.0, 2.0));
        assert_eq!(tile_pos([60.0, 70.0], false), (1.38, 1.69));
        assert_eq!(tile_pos([60.0, 70.0], true), (1.0, 2.0));
        assert_eq!(prefix("torch12", "light"), "torch");
        assert_eq!(prefix("12", "light"), "light");
        assert_eq!(prefix("", "window"), "window");
        assert!((angle_of([0.0, 1.0]) - 90.0).abs() < 1e-4);
        assert!((angle_of([0.0, -1.0]) - 270.0).abs() < 1e-4);
    }

    #[test]
    fn window_geometry_and_drag_maths() {
        let sky = Sky { direction: 90.0, ..Default::default() };
        let w = WindowDef { x: 2.0, y: 3.0, width: 2.0, height: 2.0, drop: 1.0, length: 4.0, ..Default::default() };
        let g = win_geom(&w, &sky);
        // Tiles 2..4 across, rows 2..3 tall: bottom edge at the bottom of row 3.
        assert_eq!(g.rect, [64.0, 64.0, 128.0, 128.0]);
        assert_eq!(g.sill, [[64.0, 160.0], [128.0, 160.0]], "one tile of wall below");
        assert_eq!(g.base, [96.0, 160.0]);
        // The same spot the game's light starts from.
        let l = w.light(&sky);
        assert_eq!([l.x * TILE + TILE / 2.0, l.y * TILE + TILE / 2.0], g.base);
        assert!((g.far[0] - 96.0).abs() < 1e-3 && (g.far[1] - 288.0).abs() < 1e-3, "{:?}", g.far);
        assert!(g.quad[2][0] - g.quad[3][0] > g.quad[1][0] - g.quad[0][0], "widens with distance");
        // Sheared, not rotated: the far edge stays level with a slanted sky.
        let g2 = win_geom(&w, &Sky { direction: 135.0, ..sky });
        assert!((g2.quad[2][1] - g2.quad[3][1]).abs() < 1e-3);
        assert!(g2.far[0] < g2.base[0], "135 degrees leans left");
        // Own direction wins over the sky's.
        assert_eq!(window_direction(&WindowDef { direction: Some(60.0), ..w.clone() }, &sky), 60.0);

        // Moving: the top-left corner to whole tiles, or free.
        assert_eq!(window_pos([70.0, 50.0], 1.0, false), (2.0, 2.0));
        assert_eq!(window_pos([70.0, 50.0], 2.0, false), (2.0, 3.0), "y names the bottom row");
        assert_eq!(window_pos([70.0, 50.0], 1.0, true), (2.19, 1.56));
        // Length: along the beam only, half tiles unless free, at least half a tile.
        assert_eq!(window_length([10.0, 100.0], [0.0, 1.0], false), 3.0);
        assert_eq!(window_length([10.0, 100.0], [0.0, 1.0], true), 3.13);
        assert_eq!(window_length([0.0, -50.0], [0.0, 1.0], false), 0.5);
        // Aim: 5 degree steps unless free.
        assert_eq!(window_aim([1.0, 1.1], false), 50.0);
        assert_eq!(window_aim([1.0, 1.1], true), 48.0);
    }


    #[test]
    fn windows_by_mouse_and_keyboard() {
        let mut lm = loaded();
        let mut ls = LightState { preset: Preset::Window, ..Default::default() };
        let cam = Camera { pan: [0.0, 0.0], zoom: 1.0 };
        let o = Pos2::ZERO;
        // A click on tile (1, 0) places a window there and starts moving it.
        let d = press(&mut lm, &mut ls, &cam, o, egui::pos2(40.0, 10.0), false, false).unwrap();
        assert_eq!(ls.sel.primary(), Some(Sel::Window(0)));
        let w = &lm.doc.lights.windows[0];
        assert_eq!((w.id.as_str(), w.x, w.y, w.width, w.height, w.drop, w.length, w.style), ("window1", 1.0, 0.0, 1.0, 1.0, 0.0, 5.0, WindowStyle::Arched));
        assert!(lm.doc.lights.lights.is_empty(), "no light is added");
        // Dragging snaps to whole tiles; Ctrl leaves it off the grid.
        drag(&mut lm, &mut ls, d, &cam, o, egui::pos2(75.0, 45.0), false);
        assert_eq!((lm.doc.lights.windows[0].x, lm.doc.lights.windows[0].y), (2.0, 1.0));
        drag(&mut lm, &mut ls, d, &cam, o, egui::pos2(56.0, 26.0), true);
        assert_eq!((lm.doc.lights.windows[0].x, lm.doc.lights.windows[0].y), (1.5, 0.5));
        drag(&mut lm, &mut ls, d, &cam, o, egui::pos2(72.0, 42.0), false);
        lm.doc.seal_lights();
        assert_eq!(lm.doc.undo(), Some(false));
        assert!(lm.doc.lights.windows.is_empty(), "placing and dragging is one step");
        lm.doc.redo();
        // The length handle at the far end of the beam.
        let g = win_geom(&lm.doc.lights.windows[0], &lm.doc.lights.sky);
        let far = screen(&cam, o, g.far);
        let d = press(&mut lm, &mut ls, &cam, o, far, false, false).unwrap();
        assert_eq!(d, Drag::WinLength { i: 0 });
        drag(&mut lm, &mut ls, d, &cam, o, egui::pos2(g.base[0] + g.dir[0] * 64.0, g.base[1] + g.dir[1] * 64.0), false);
        assert_eq!(lm.doc.lights.windows[0].length, 2.0);
        // Pressing the window itself selects and moves it.
        ls.sel.clear();
        let d = press(&mut lm, &mut ls, &cam, o, egui::pos2(80.0, 48.0), false, false).unwrap();
        assert!(matches!(d, Drag::WinMove { i: 0, .. }));
        assert_eq!(ls.sel.primary(), Some(Sel::Window(0)));
        // Copy, paste, duplicate, delete.
        ls.hover = None;
        assert!(copy(&lm, &mut ls).unwrap().contains("window1"));
        assert_eq!(ls.clip.as_ref().map(|c| matches!(c, Clip::Window(_))), Some(true));
        paste(&mut lm, &mut ls).unwrap();
        assert_eq!(lm.doc.lights.windows.len(), 2);
        assert_eq!((lm.doc.lights.windows[1].id.as_str(), lm.doc.lights.windows[1].x), ("window2", 3.0), "moved off the original");
        assert_eq!(ls.sel.primary(), Some(Sel::Window(1)));
        duplicate(&mut lm, &mut ls).unwrap();
        assert_eq!((lm.doc.lights.windows.len(), lm.doc.lights.windows[2].x), (3, 4.0));
        assert!(delete(&mut lm, &mut ls).unwrap().contains("window3"));
        assert_eq!((lm.doc.lights.windows.len(), ls.sel.primary()), (2, None));
        // A light selected copies as a light.
        ls.preset = Preset::Torch;
        press(&mut lm, &mut ls, &cam, o, egui::pos2(16.0, 80.0), true, false).unwrap();
        assert_eq!(ls.sel.primary(), Some(Sel::Light(0)));
        copy(&lm, &mut ls).unwrap();
        assert!(matches!(ls.clip, Some(Clip::Light(_))));
        // Undo past the window drops a selection of it.
        ls.sel.set(Some(Sel::Window(1)));
        lm.doc.lights.windows.truncate(1);
        fix_selection(&lm, &mut ls);
        assert_eq!(ls.sel.primary(), None);
    }

    #[test]
    fn script_ops_edit_windows_sky_and_settings() {
        let mut lm = loaded();
        let mut ls = LightState::default();
        script(&mut lm, &mut ls, "window add 3,1; window add 5,1 id=east width=2 style=none drop=1 length=6; window select 1");
        let f = &lm.doc.lights;
        assert_eq!(f.windows.len(), 2);
        assert_eq!((f.windows[0].id.as_str(), f.windows[0].x, f.windows[0].y), ("window1", 3.0, 1.0));
        let e = &f.windows[1];
        assert_eq!((e.id.as_str(), e.width, e.style, e.drop, e.length), ("east", 2.0, WindowStyle::None, 1.0, 6.0));
        assert_eq!(ls.sel.primary(), Some(Sel::Window(0)));
        script(&mut lm, &mut ls, "window set 2 direction=120 color=#a0b0c0 shadows=off switch=4 intensity=0.5; window move 1 4,2");
        let e = &lm.doc.lights.windows[1];
        assert_eq!((e.direction, e.color, e.shadows, e.switch, e.intensity), (Some(120.0), Some([0xa0, 0xb0, 0xc0]), Some(false), Some(4), 0.5));
        assert_eq!((lm.doc.lights.windows[0].x, lm.doc.lights.windows[0].y), (4.0, 2.0));
        script(&mut lm, &mut ls, "window set 2 direction=sky color=sky");
        assert_eq!((lm.doc.lights.windows[1].direction, lm.doc.lights.windows[1].color), (None, None));
        script(&mut lm, &mut ls, "sky dusk; sky outdoor=on intensity=0.8; light map bounce=0.7 exposure=1.25 character_shadows=off; ambient sources");
        let f = &lm.doc.lights;
        assert_eq!((f.sky.color, f.sky.intensity, f.sky.outdoor), ([255, 150, 88], 0.8, true));
        assert_eq!((f.bounce, f.exposure, f.character_shadows), (0.7, 1.25, false));
        assert_eq!((f.ambient, f.darkness), ([0, 0, 0], 1.0));
        script(&mut lm, &mut ls, "light add 2,2 window; light add 1,1 torch; light set 1 height=2 sprite=!Flame,0,2,on; light select 1");
        assert_eq!(lm.doc.lights.windows.len(), 3, "the window preset adds a window");
        let l = &lm.doc.lights.lights[0];
        assert_eq!((l.height, l.sprite.clone()), (2.0, Some(rgx_core::lights::Fixture { name: "!Flame".into(), index: 0, direction: 2, animate: true })));
        assert_eq!(ls.sel.primary(), Some(Sel::Light(0)));
        script(&mut lm, &mut ls, "window delete 1; sky none");
        assert_eq!(lm.doc.lights.windows.len(), 2);
        assert_eq!(ls.sel.primary(), None);
        assert_eq!((lm.doc.lights.sky.intensity, lm.doc.lights.sky.outdoor), (0.0, false));
        let mut opts = ViewOptions::default();
        assert!(run(&mut lm, &mut ls, &mut opts, &LightOp::WindowSelect { n: Some(vec![9]), add: false }).is_err());
        assert!(run(&mut lm, &mut ls, &mut opts, &LightOp::WindowSet { n: 1, settings: vec![("style".into(), "gothic".into())] }).is_err());
    }

    /// A press and release at `a`, dragging to `b` on the way.
    fn gesture(lm: &mut LoadedMap, ls: &mut LightState, a: Pos2, b: Pos2, ctrl: bool, shift: bool) -> Option<Drag> {
        let cam = Camera { pan: [0.0, 0.0], zoom: 1.0 };
        let d = press(lm, ls, &cam, Pos2::ZERO, a, ctrl, shift)?;
        drag(lm, ls, d, &cam, Pos2::ZERO, b, ctrl);
        release(lm, ls, d);
        Some(d)
    }

    #[test]
    fn several_by_mouse_moved_and_deleted_together() {
        let mut lm = loaded();
        let mut ls = LightState::default();
        // Lights at tiles (0,0), (2,0), (2,3) of the 3x4 map: screen (16,16), (80,16), (80,112).
        script(&mut lm, &mut ls, "light add 0,0; light add 2,0; light add 2,3; light select none");
        let (l0, l1, l2) = (egui::pos2(16.0, 16.0), egui::pos2(80.0, 16.0), egui::pos2(80.0, 112.0));
        // A plain click selects one, as before.
        gesture(&mut lm, &mut ls, l0, l0, false, false);
        assert_eq!(ls.sel.iter().collect::<Vec<_>>(), [Sel::Light(0)]);
        // Shift- and Ctrl-clicks add (the newest is the primary), and take out.
        gesture(&mut lm, &mut ls, l1, l1, false, true);
        gesture(&mut lm, &mut ls, l2, l2, true, false);
        assert_eq!((ls.sel.len(), ls.sel.primary()), (3, Some(Sel::Light(2))));
        gesture(&mut lm, &mut ls, l0, l0, true, false);
        assert_eq!(ls.sel.lights(), [1, 2]);
        assert_eq!(lm.doc.lights.lights[2].x, 2.0, "a Ctrl-click does not snap-move the light");
        gesture(&mut lm, &mut ls, l0, l0, false, true);
        assert_eq!(ls.sel.len(), 3);
        // Dragging one moves them all by the same offset, as one undo step.
        let undo_before = lm.doc.lights.clone();
        gesture(&mut lm, &mut ls, l1, l1 + egui::vec2(0.0, 32.0), false, false);
        let ys: Vec<f32> = lm.doc.lights.lights.iter().map(|l| l.y).collect();
        assert_eq!(ys, [1.0, 1.0, 4.0]);
        assert_eq!(ls.sel.len(), 3, "dragging keeps the selection");
        assert_eq!(lm.doc.undo(), Some(false));
        assert_eq!(lm.doc.lights, undo_before);
        // A plain click on one of several selects only it.
        gesture(&mut lm, &mut ls, l1, l1, false, false);
        assert_eq!(ls.sel.iter().collect::<Vec<_>>(), [Sel::Light(1)]);
        // Ctrl-dragging a light that is not selected adds it and moves both.
        gesture(&mut lm, &mut ls, l0, l0 + egui::vec2(32.0, 32.0), true, false);
        assert_eq!(ls.sel.lights(), [0, 1]);
        assert_eq!((lm.doc.lights.lights[0].x, lm.doc.lights.lights[0].y, lm.doc.lights.lights[1].y), (1.0, 1.0, 1.0));
        lm.doc.undo();
        // Shift-drag a marquee over the top row adds what it covers...
        ls.sel.set(Some(Sel::Light(2)));
        gesture(&mut lm, &mut ls, egui::pos2(5.0, 60.0), egui::pos2(95.0, 2.0), false, true);
        assert_eq!((ls.sel.lights(), ls.sel.primary()), (vec![0, 1, 2], Some(Sel::Light(2))));
        assert!(ls.marquee.is_none());
        assert_eq!(lm.doc.lights.lights.len(), 3, "a Shift press on empty space adds no light");
        // ...one started off the map replaces the selection.
        gesture(&mut lm, &mut ls, egui::pos2(120.0, 130.0), egui::pos2(60.0, 100.0), false, false);
        assert_eq!(ls.sel.lights(), [2]);
        // Ctrl+A, then Delete removes all of them in one step.
        script(&mut lm, &mut ls, "window add 1,1");
        assert!(select_all(&lm, &mut ls).contains("3 lights and a window"));
        assert!(delete(&mut lm, &mut ls).unwrap().contains("3 lights and a window"));
        assert!(lm.doc.lights.lights.is_empty() && lm.doc.lights.windows.is_empty() && ls.sel.is_empty());
        lm.doc.undo();
        assert_eq!((lm.doc.lights.lights.len(), lm.doc.lights.windows.len()), (3, 1));
        // Duplicate copies them all and selects the copies; undo is one step.
        select_all(&lm, &mut ls);
        assert!(duplicate(&mut lm, &mut ls).unwrap().contains("3 lights and a window"));
        assert_eq!((lm.doc.lights.lights.len(), lm.doc.lights.windows.len()), (6, 2));
        assert_eq!((ls.sel.lights(), ls.sel.windows()), (vec![3, 4, 5], vec![1]));
        assert_eq!(lm.doc.lights.lights[3].x, lm.doc.lights.lights[0].x + 1.0);
        lm.doc.undo();
        fix_selection(&lm, &mut ls);
        assert!(ls.sel.is_empty());
        // Copy and paste of a group keeps its layout.
        script(&mut lm, &mut ls, "light select 1 3");
        copy(&lm, &mut ls).unwrap();
        ls.hover = None;
        paste(&mut lm, &mut ls).unwrap();
        let f = &lm.doc.lights;
        assert_eq!(f.lights.len(), 5);
        assert_eq!(((f.lights[3].x, f.lights[3].y), (f.lights[4].x, f.lights[4].y)), ((1.0, 0.0), (3.0, 3.0)));
        assert_eq!(ls.sel.lights(), [3, 4]);
    }

    #[test]
    fn one_change_sets_all_selected_as_one_undo_step() {
        let mut lm = loaded();
        let mut ls = LightState::default();
        script(&mut lm, &mut ls, "light add 0,0; light add 2,0 candle; light add 2,3; light set 3 radius=6; light select 1 2 3");
        let before = lm.doc.lights.clone();
        let li = ls.sel.lights();
        let mixed = lightsel::mixed_light_keys(&li.iter().map(|&i| &lm.doc.lights.lights[i]).collect::<Vec<_>>());
        assert!(mixed.contains("radius") && mixed.contains("color"));
        // A slider dragged over several frames, as the Details panel commits it.
        for r in [2.0, 2.5, 3.5] {
            let mut f = lm.doc.lights.clone();
            let mut l = f.lights[0].clone();
            l.radius = r;
            let what = spread_light(&mut f, 0, l, &li, "radius");
            commit(&mut lm, Ed { key: Some(("radius", true)) }, what, f);
        }
        lm.doc.seal_lights();
        assert!(lm.doc.lights.lights.iter().all(|l| l.radius == 3.5));
        assert_eq!(lm.doc.lights.lights[1].color, before.lights[1].color, "the candle keeps its colour");
        assert_eq!(lm.doc.undo(), Some(false));
        assert_eq!(lm.doc.lights, before, "one undo step");
    }
}
