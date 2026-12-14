//! The event graphic picker: any sheet in `Graphics/Characters` (one cell of
//! it: character, direction and pattern), a B-E tile of the map's own
//! tileset, or nothing. RPG Maker's tile graphic can only name a tile of the
//! map's tileset, so tiles of other tilesets are not offered here.

use crate::doc::MapDoc;
use crate::rpg::{self, Graphic};
use crate::script::GraphicSpec;
use crate::viewport::{LoadedMap, Tex};
use eframe::egui::{self, Color32, Rect, Sense, Stroke};
use rgx_core::vfs::Vfs;
use rgx_formats::marshal::Value;

/// Writes a page's graphic as one undo step.
pub fn apply(doc: &mut MapDoc, event: u32, page: usize, g: &GraphicSpec) {
    doc.modify_event(event, None, |ev| {
        let Some(Value::Array(pages)) = ev.ivar_mut("@pages") else { return };
        let Some(p) = pages.get_mut(page) else { return };
        if !matches!(p.ivar("@graphic"), Some(Value::Object { .. })) {
            p.set_ivar("@graphic", Value::Object { class: "RPG::Event::Page::Graphic".into(), ivars: Vec::new() });
        }
        let Some(gv) = p.ivar_mut("@graphic") else { return };
        gv.set_ivar("@tile_id", Value::Int(g.tile_id as i64));
        gv.set_ivar("@character_name", Value::Str(g.character_name.clone().into_bytes()));
        gv.set_ivar("@character_index", Value::Int(g.character_index as i64));
        gv.set_ivar("@direction", Value::Int(g.direction as i64));
        gv.set_ivar("@pattern", Value::Int(g.pattern as i64));
    });
    doc.seal();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    None,
    Character,
    Tile,
}

/// What the picked graphic is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// The page `page` of event `event`.
    Page,
    /// The `[[graphic]]` light rule with this index, or a new rule.
    Rule(Option<usize>),
    /// The visible source drawn at `[[light]]` number i.
    Fixture(usize),
}

/// An open picker for one event page or light rule.
pub struct Picker {
    pub map: u32,
    pub event: u32,
    pub page: usize,
    pub purpose: Purpose,
    /// For a light's visible source: other selected lights it also goes to.
    pub also: Vec<usize>,
    spec: GraphicSpec,
    kind: Kind,
    search: String,
    /// Tile sheet shown: 0..3 for B..E.
    sheet: usize,
}

impl Picker {
    pub fn new(map: u32, event: u32, page: usize, g: &Graphic) -> Picker {
        let spec = GraphicSpec {
            tile_id: g.tile_id,
            character_name: g.character_name.clone(),
            character_index: g.character_index,
            direction: if matches!(g.direction, 2 | 4 | 6 | 8) { g.direction } else { 2 },
            pattern: g.pattern,
        };
        let kind = if g.tile_id > 0 {
            Kind::Tile
        } else if g.character_name.is_empty() {
            Kind::None
        } else {
            Kind::Character
        };
        let sheet = if (0..1024).contains(&g.tile_id) { (g.tile_id / 256) as usize } else { 0 };
        Picker { map, event, page, purpose: Purpose::Page, also: Vec::new(), spec, kind, search: String::new(), sheet }
    }

    /// A picker for a light rule's character sheet (`rule` None: a new rule).
    pub fn for_rule(map: u32, rule: Option<usize>, name: &str, index: Option<u32>) -> Picker {
        let g = Graphic { tile_id: 0, character_name: name.to_string(), character_index: index.unwrap_or(0) as i32, direction: 2, pattern: 1 };
        let mut p = Picker::new(map, 0, 0, &g);
        p.kind = Kind::Character;
        p.purpose = Purpose::Rule(rule);
        p
    }

    /// A picker for the graphic drawn at light `light` (its visible source).
    pub fn for_fixture(map: u32, light: usize, cur: Option<&rgx_core::lights::Fixture>) -> Picker {
        let g = Graphic {
            tile_id: 0,
            character_name: cur.map_or(String::new(), |f| f.name.clone()),
            character_index: cur.map_or(0, |f| f.index as i32),
            direction: cur.map_or(2, |f| f.direction as i32),
            pattern: 1,
        };
        let mut p = Picker::new(map, 0, 0, &g);
        p.kind = Kind::Character;
        p.purpose = Purpose::Fixture(light);
        p
    }
}

/// One line describing a graphic.
pub fn describe(g: &Graphic) -> String {
    if g.tile_id > 0 {
        format!("tile {}", g.tile_id)
    } else if g.character_name.is_empty() {
        "(none)".into()
    } else {
        format!("{} [{}] dir {} pattern {}", g.character_name, g.character_index, g.direction, g.pattern)
    }
}

/// Sheet names (without folder and extension) under Graphics/Characters.
pub fn character_names<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = paths
        .filter_map(|p| {
            let lower = p.to_lowercase();
            let rest = lower.strip_prefix("graphics/characters/")?;
            let ext = rest.rsplit_once('.')?.1;
            crate::viewport::IMAGE_EXTS.contains(&ext).then(|| {
                let name = &p["graphics/characters/".len()..];
                name[..name.len() - ext.len() - 1].to_string()
            })
        })
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out.dedup();
    out
}

/// Cell (character index, direction, pattern) under sheet pixel (x, y).
pub fn cell_at(name: &str, w: f32, h: f32, x: f32, y: f32) -> Option<(i32, i32, i32)> {
    let single = rpg::is_single_character(name);
    let (cols, rows) = if single { (3.0, 4.0) } else { (12.0, 8.0) };
    let (cw, ch) = (w / cols, h / rows);
    if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) || cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    let (cx, cy) = ((x / cw) as i32, (y / ch) as i32);
    let index = if single { 0 } else { cx / 3 + (cy / 4) * 4 };
    let direction = [2, 4, 6, 8][(cy % 4) as usize];
    Some((index, direction, cx % 3))
}

/// Draws the picker; returns true while it stays open.
pub fn window(ctx: &egui::Context, p: &mut Picker, lm: &mut LoadedMap, vfs: &Vfs, names: &[String], log: &mut Vec<String>) -> bool {
    let mut open = true;
    let mut done = None;
    let title = match p.purpose {
        Purpose::Page => format!("Graphic: event {:03} page {}", p.event, p.page + 1),
        Purpose::Rule(Some(r)) => format!("Graphic: light rule {}", r + 1),
        Purpose::Rule(None) => "Graphic: new light rule".to_string(),
        Purpose::Fixture(i) if p.also.is_empty() => format!("Graphic: visible source of light {}", i + 1),
        Purpose::Fixture(_) => format!("Graphic: visible source of {} lights", p.also.len() + 1),
    };
    // A fixed body height keeps the window (and its buttons) on screen.
    let h = (ctx.screen_rect().height() - 200.0).clamp(160.0, 460.0);
    egui::Window::new(title)
        .id(egui::Id::new("graphic-picker"))
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.screen_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_size([720.0, h + 70.0])
        .open(&mut open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut p.kind, Kind::Character, "Character");
                if p.purpose == Purpose::Page {
                    ui.selectable_value(&mut p.kind, Kind::Tile, "Tile (map's tileset)");
                    ui.selectable_value(&mut p.kind, Kind::None, "None");
                } else if let Purpose::Fixture(_) = p.purpose {
                    ui.weak("The light draws this cell at its tile, feet on the tile like an event.");
                } else {
                    ui.weak("Every event showing this sheet (and character) gets the rule's light.");
                }
            });
            ui.separator();
            let body = egui::vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(body, egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_min_size(body);
                ui.set_max_size(body);
                match p.kind {
                    Kind::None => {}
                    Kind::Character => characters(ui, p, lm, vfs, names, log, h),
                    Kind::Tile => tiles(ui, p, lm, h),
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let g = result(p);
                ui.label(describe(&Graphic {
                    tile_id: g.tile_id,
                    character_name: g.character_name.clone(),
                    character_index: g.character_index,
                    direction: g.direction,
                    pattern: g.pattern,
                }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                    if ui.button("OK").clicked() {
                        done = Some(true);
                    }
                });
            });
        });
    if done == Some(true) && p.purpose != Purpose::Page {
        let g = result(p);
        if let Purpose::Rule(rule) = p.purpose {
            if g.character_name.is_empty() {
                log.push("No sheet chosen; the light rule is unchanged".into());
            } else {
                let index = (!rpg::is_single_character(&g.character_name)).then_some(g.character_index.clamp(0, 7) as u32);
                crate::lightui::apply_rule_graphic(&mut lm.doc, rule, &g.character_name, index);
                log.push(format!("Light rule graphic: {} {:?}", g.character_name, index));
            }
        } else if let Purpose::Fixture(i) = p.purpose {
            if g.character_name.is_empty() {
                log.push("No sheet chosen; the light's source is unchanged".into());
            } else {
                let index = if rpg::is_single_character(&g.character_name) { 0 } else { g.character_index.clamp(0, 7) as u32 };
                let dir = if matches!(g.direction, 2 | 4 | 6 | 8) { g.direction as u32 } else { 2 };
                let lights: Vec<usize> = std::iter::once(i).chain(p.also.iter().copied()).collect();
                crate::lightui::apply_fixture_graphic(&mut lm.doc, &lights, &g.character_name, index, dir);
                match lights.len() {
                    1 => log.push(format!("Light {} source: {} [{}]", i + 1, g.character_name, index)),
                    n => log.push(format!("Source of {n} lights: {} [{}]", g.character_name, index)),
                }
            }
        }
    } else if done == Some(true) {
        let g = result(p);
        apply(&mut lm.doc, p.event, p.page, &g);
        log.push(format!("Event {:03} page {} graphic: {}", p.event, p.page + 1, if g.tile_id > 0 { format!("tile {}", g.tile_id) } else { g.character_name.clone() }));
    }
    open && done.is_none()
}

/// The graphic the picker's current choice writes.
fn result(p: &Picker) -> GraphicSpec {
    match p.kind {
        Kind::None => GraphicSpec { direction: p.spec.direction, ..Default::default() },
        Kind::Character => GraphicSpec { tile_id: 0, ..p.spec.clone() },
        Kind::Tile => GraphicSpec { tile_id: p.spec.tile_id.max(1), character_name: String::new(), character_index: 0, ..p.spec.clone() },
    }
}

fn characters(ui: &mut egui::Ui, p: &mut Picker, lm: &mut LoadedMap, vfs: &Vfs, names: &[String], log: &mut Vec<String>, h: f32) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(220.0, h), |ui| {
            ui.vertical(|ui| {
                ui.add(egui::TextEdit::singleline(&mut p.search).hint_text("Search sheets").desired_width(210.0));
                let needle = p.search.to_lowercase();
                let shown: Vec<&String> = names.iter().filter(|n| needle.is_empty() || n.to_lowercase().contains(&needle)).collect();
                ui.weak(format!("{} of {}", shown.len(), names.len()));
                let row = ui.text_style_height(&egui::TextStyle::Body) + 2.0;
                egui::ScrollArea::vertical().id_salt("graphic-files").max_height(h - 50.0).min_scrolled_height(h - 50.0).auto_shrink([false, false]).show_rows(ui, row, shown.len(), |ui, rows| {
                    for n in &shown[rows] {
                        if ui.selectable_label(p.spec.character_name == **n, n.as_str()).clicked() {
                            p.spec.character_name = (*n).clone();
                            p.spec.character_index = 0;
                            p.spec.pattern = p.spec.pattern.clamp(0, 2);
                        }
                    }
                });
            });
        });
        ui.separator();
        ui.vertical(|ui| {
            let name = p.spec.character_name.clone();
            if name.is_empty() {
                ui.weak("Choose a sheet.");
                return;
            }
            lm.ensure_char(ui.ctx(), vfs, &name, log);
            let Some(Some(tex)) = lm.chars.get(&name).cloned() else {
                ui.weak("This sheet could not be loaded.");
                return;
            };
            ui.horizontal(|ui| {
                ui.label("Direction");
                for (d, l) in [(2, "Down"), (4, "Left"), (6, "Right"), (8, "Up")] {
                    ui.selectable_value(&mut p.spec.direction, d, l);
                }
                ui.label("Pattern");
                for k in 0..3 {
                    ui.selectable_value(&mut p.spec.pattern, k, k.to_string());
                }
            });
            sheet_grid(ui, p, &name, &tex, h - 30.0);
        });
    });
}

/// The whole sheet with its cell grid; a click picks character, direction
/// and pattern at once.
fn sheet_grid(ui: &mut egui::Ui, p: &mut Picker, name: &str, tex: &Tex, h: f32) {
    let max_h = h;
    let [w, h] = tex.size;
    egui::ScrollArea::both().id_salt("graphic-sheet").max_height(max_h).auto_shrink([false, false]).show(ui, |ui| {
        let scale = (ui.available_width() / w).min(max_h / h).clamp(0.25, 2.0);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w * scale, h * scale), Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0f32, Color32::from_gray(48));
        painter.image(tex.handle.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        let single = rpg::is_single_character(name);
        let (cols, rows) = if single { (3, 4) } else { (12, 8) };
        let (cw, ch) = (rect.width() / cols as f32, rect.height() / rows as f32);
        let thin = Stroke::new(1.0f32, Color32::from_white_alpha(30));
        for c in 1..cols {
            let x = rect.min.x + c as f32 * cw;
            let s = if c % 3 == 0 { Stroke::new(1.0f32, Color32::from_white_alpha(120)) } else { thin };
            painter.line_segment([egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)], s);
        }
        for r in 1..rows {
            let y = rect.min.y + r as f32 * ch;
            let s = if r % 4 == 0 { Stroke::new(1.0f32, Color32::from_white_alpha(120)) } else { thin };
            painter.line_segment([egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)], s);
        }
        if let Some(cell) = rpg::character_cell(name, p.spec.character_index, p.spec.direction, p.spec.pattern, w as u32, h as u32) {
            let [sx, sy, sw, sh] = cell.src;
            let r = Rect::from_min_size(rect.min + egui::vec2(sx, sy) * scale, egui::vec2(sw, sh) * scale);
            painter.rect_stroke(r, 0.0f32, Stroke::new(2.0f32, Color32::from_rgb(255, 160, 40)));
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let local = (pos - rect.min) / scale;
                if let Some((index, direction, pattern)) = cell_at(name, w, h, local.x, local.y) {
                    p.spec.character_index = index;
                    p.spec.direction = direction;
                    p.spec.pattern = pattern;
                }
            }
        }
    });
}

/// B-E sheets of the map's tileset; a click picks a tile.
fn tiles(ui: &mut egui::Ui, p: &mut Picker, lm: &LoadedMap, h: f32) {
    ui.horizontal(|ui| {
        for (i, l) in ["B", "C", "D", "E"].iter().enumerate() {
            ui.selectable_value(&mut p.sheet, i, *l);
        }
    });
    let Some(Some(tex)) = lm.sheets.get(5 + p.sheet) else {
        ui.weak("The map's tileset has no image for this sheet.");
        ui.allocate_space(egui::vec2(ui.available_width(), h - 30.0));
        return;
    };
    egui::ScrollArea::vertical().id_salt(("graphic-tiles", p.sheet)).max_height(h - 30.0).auto_shrink([false, false]).show(ui, |ui| {
        let [w, sh] = tex.size;
        let scale = (ui.available_width() / w).clamp(0.5, 1.5);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w * scale, sh * scale), Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0f32, Color32::from_gray(48));
        painter.image(tex.handle.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        let t = 32.0 * scale;
        // Sheet layout: two 8x16 halves; tile n at ((n/128)*8 + n%8, (n%128)/8).
        let id = p.spec.tile_id;
        if (p.sheet as i32 * 256..(p.sheet as i32 + 1) * 256).contains(&id) {
            let n = id % 256;
            let (cx, cy) = ((n / 128) * 8 + n % 8, (n % 128) / 8);
            let r = Rect::from_min_size(rect.min + egui::vec2(cx as f32 * t, cy as f32 * t), egui::vec2(t, t));
            painter.rect_stroke(r, 0.0f32, Stroke::new(2.0f32, Color32::from_rgb(255, 160, 40)));
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let (cx, cy) = (((pos.x - rect.min.x) / t) as i32, ((pos.y - rect.min.y) / t) as i32);
                if (0..16).contains(&cx) && (0..16).contains(&cy) {
                    let n = (cx / 8) * 128 + cy * 8 + cx % 8;
                    // Tile 0 of B is the "no tile" tile; it cannot be a graphic.
                    if n + p.sheet as i32 * 256 > 0 {
                        p.spec.tile_id = n + p.sheet as i32 * 256;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::synthetic_map;

    #[test]
    fn apply_writes_one_step() {
        let mut d = MapDoc::new(7, synthetic_map(), &mut Vec::new()).unwrap();
        let g = GraphicSpec { tile_id: 0, character_name: "Actor1".into(), character_index: 5, direction: 6, pattern: 2 };
        apply(&mut d, 1, 0, &g);
        let p = &d.event(1).unwrap().pages[0].graphic;
        assert_eq!((p.character_name.as_str(), p.character_index, p.direction, p.pattern, p.tile_id), ("Actor1", 5, 6, 2, 0));
        apply(&mut d, 1, 0, &GraphicSpec { tile_id: 300, direction: 2, ..Default::default() });
        assert_eq!(d.event(1).unwrap().pages[0].graphic.tile_id, 300);
        d.undo();
        assert_eq!(d.event(1).unwrap().pages[0].graphic.character_name, "Actor1");
        d.undo();
        assert!(d.event(1).unwrap().pages[0].graphic.is_empty());
        assert!(!d.can_undo());
        // Saved as a proper Graphic object.
        d.redo();
        let back = rgx_formats::marshal::load(&d.to_bytes()).unwrap();
        let Some(Value::Hash(pairs)) = back.ivar("@events") else { panic!() };
        let page = &pairs.iter().find(|(k, _)| k.as_int() == Some(1)).unwrap().1.ivar("@pages").unwrap().as_array().unwrap()[0];
        assert!(matches!(page.ivar("@graphic"), Some(Value::Object { class, .. }) if class == "RPG::Event::Page::Graphic"));
        assert_eq!(page.ivar("@unknown_extra"), Some(&Value::Str("keep me".into())));
    }

    #[test]
    fn cells_and_names() {
        // 8-character sheet 384x256: cells 32x32.
        assert_eq!(cell_at("Actor1", 384.0, 256.0, 0.0, 0.0), Some((0, 2, 0)));
        assert_eq!(cell_at("Actor1", 384.0, 256.0, 100.0, 40.0), Some((1, 4, 0)));
        assert_eq!(cell_at("Actor1", 384.0, 256.0, 383.0, 255.0), Some((7, 8, 2)));
        assert_eq!(cell_at("$Big", 96.0, 128.0, 70.0, 100.0), Some((0, 8, 2)));
        assert_eq!(cell_at("Actor1", 384.0, 256.0, 400.0, 0.0), None);
        let names = character_names(
            ["Graphics/Characters/b.png", "Graphics/Characters/!$A.PNG", "Graphics/Faces/x.png", "Graphics/Characters/readme.txt"].into_iter(),
        );
        assert_eq!(names, vec!["!$A", "b"]);
    }
}
