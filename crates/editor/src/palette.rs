//! The Tileset palette: a tileset's sheets as tabs, drawn with the same
//! tilemap builder as the viewport. Click picks a tile, drag picks a
//! rectangle (a stamp). The map's own tileset is shown by default; any other
//! tileset can be chosen, and its tiles are painted on an extra layer.
//! The Layers list sits above the sheets.

use crate::autotile::{self, kind_base, style_of, Style, KINDS};
use crate::layers;
use crate::tools::{normalize, Brush};
use crate::viewport::{Batcher, LoadedMap, ToolState};
use eframe::egui::{self, Color32, Sense, Stroke};
use rgx_tilemap::{build, Layers, MapData};

pub const COLS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    A,
    B,
    C,
    D,
    E,
}

impl Sheet {
    pub const ALL: [Sheet; 5] = [Sheet::A, Sheet::B, Sheet::C, Sheet::D, Sheet::E];

    pub fn label(self) -> &'static str {
        match self {
            Sheet::A => "A",
            Sheet::B => "B",
            Sheet::C => "C",
            Sheet::D => "D",
            Sheet::E => "E",
        }
    }

    pub fn parse(s: &str) -> Option<Sheet> {
        Sheet::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(s))
    }
}

pub struct Palette {
    pub sheet: Sheet,
    /// Tileset shown; `None` follows the current map's own.
    pub tileset: Option<usize>,
    /// Text typed into the tileset chooser.
    search: String,
    /// Cell where a drag started.
    drag: Option<(usize, usize)>,
    /// Highlighted cells: tileset, sheet and inclusive [x0, y0, x1, y1].
    sel: Option<(Option<usize>, Sheet, [usize; 4])>,
}

impl Palette {
    pub fn new(sheet: Sheet) -> Palette {
        Palette { sheet, tileset: None, search: String::new(), drag: None, sel: None }
    }
}

/// The tileset chooser: "Map tileset" or any tileset by `choices`
/// ((id, label) pairs). Returns true when the choice changed.
fn tileset_combo(ui: &mut egui::Ui, pal: &mut Palette, own: Option<usize>, choices: &[(usize, String)]) -> bool {
    let label_of = |id: usize| choices.iter().find(|(i, _)| *i == id).map_or_else(|| format!("{id}"), |(_, l)| l.clone());
    let current = match (pal.tileset, own) {
        (None, Some(o)) => format!("Map tileset ({})", label_of(o)),
        (None, None) => "Map tileset".to_string(),
        (Some(t), _) => label_of(t),
    };
    let before = pal.tileset;
    let id = ui.make_persistent_id("palette-tileset");
    egui::ComboBox::from_id_salt(id).width(ui.available_width() - 8.0).selected_text(current).height(360.0).show_ui(ui, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut pal.search).hint_text("Search tilesets"));
        if !r.has_focus() && pal.search.is_empty() {
            r.request_focus();
        }
        ui.selectable_value(&mut pal.tileset, None, "Map tileset");
        let needle = pal.search.to_lowercase();
        for (tid, label) in choices.iter().filter(|(_, l)| needle.is_empty() || l.to_lowercase().contains(&needle)) {
            let text = if Some(*tid) == own { format!("{label}  (map)") } else { label.clone() };
            ui.selectable_value(&mut pal.tileset, Some(*tid), text);
        }
    });
    if pal.tileset == own && own.is_some() {
        pal.tileset = None;
    }
    pal.tileset != before
}

/// Global autotile kind ranges per A sheet (A1..A4).
const KIND_SHEET: [(u16, u16); 4] = [(0, 16), (16, 48), (48, 80), (80, 128)];

fn sheet_of_kind(kind: u16) -> usize {
    KIND_SHEET.iter().position(|&(a, b)| (a..b).contains(&kind)).unwrap_or(0)
}

/// Palette cells (row-major, `COLS` wide) for a tab. `loaded[i]` says
/// whether tileset sheet i (A1..E) has an image; cells of missing sheets
/// are `None`.
pub fn cells(sheet: Sheet, loaded: &[bool; 9]) -> Vec<Option<i16>> {
    match sheet {
        Sheet::A => {
            let kinds = (0..KINDS).map(|k| loaded[sheet_of_kind(k)].then(|| kind_base(k) + autotile::icon_shape(style_of(k))));
            let a5 = (0..128).map(|n| loaded[4].then_some(1536 + n));
            kinds.chain(a5).collect()
        }
        _ => {
            let i = Sheet::ALL.iter().position(|s| *s == sheet).unwrap_or(1) - 1;
            (0..256).map(|n| loaded[5 + i].then_some((i * 256 + n) as i16)).collect()
        }
    }
}

/// Short description of a brush id.
pub fn describe(id: i16) -> String {
    if let Some(kind) = autotile::kind_of(id) {
        let s = sheet_of_kind(kind);
        let style = match style_of(kind) {
            Style::Floor => "floor",
            Style::Wall => "wall",
            Style::Waterfall => "waterfall",
        };
        return format!("A{} kind {} ({style}, id {})", s + 1, kind - KIND_SHEET[s].0, kind_base(kind));
    }
    match id {
        1536..=1663 => format!("A5 #{} (id {id})", id - 1536),
        0..=1023 => format!("{} #{} (id {id})", ["B", "C", "D", "E"][(id / 256) as usize], id % 256),
        _ => format!("id {id}"),
    }
}

/// The palette tab. `choices` labels every tileset as (id, "id: name").
pub fn show(
    ui: &mut egui::Ui,
    lm: Option<&mut LoadedMap>,
    pal: &mut Palette,
    tools: &mut ToolState,
    choices: &[(usize, String)],
    shown: &dyn Fn(&str) -> String,
) {
    let own = lm.as_ref().map(|lm| lm.doc.map.tileset_id);
    tileset_combo(ui, pal, own, choices);
    ui.horizontal(|ui| {
        for s in Sheet::ALL {
            ui.selectable_value(&mut pal.sheet, s, s.label());
        }
    });
    let b = &tools.brush;
    let what = if b.w * b.h == 1 { describe(b.ids.first().copied().unwrap_or(0)) } else { format!("{}x{} stamp", b.w, b.h) };
    let from = b.tileset.filter(|t| Some(*t) != own).map_or(String::new(), |t| format!(" from tileset {t}"));
    ui.label(format!("Brush: {what}{from}"));
    let Some(lm) = lm else {
        ui.weak("Open a map to see its tileset.");
        return;
    };
    let name_of = |id: usize| choices.iter().find(|(i, _)| *i == id).map_or_else(|| id.to_string(), |(_, l)| l.clone());
    egui::CollapsingHeader::new(format!("Layers ({} extra)", lm.doc.extra.len())).id_salt("palette-layers").default_open(true).show(ui, |ui| {
        let out = layers::list(ui, lm, tools, &name_of, shown);
        if let Some(t) = out.show_tileset {
            pal.tileset = t.filter(|&t| Some(t) != own);
        }
        if out.tiles_changed {
            lm.tiles_changed();
        }
    });
    let ts = pal.tileset.unwrap_or(lm.doc.map.tileset_id);
    let Some((sheets, flags)) = lm.sheets_for(ts) else {
        ui.weak("Loading tileset…");
        ui.ctx().request_repaint();
        return;
    };
    let loaded: [bool; 9] = std::array::from_fn(|i| sheets[i].is_some());
    let ids = cells(pal.sheet, &loaded);
    if ids.iter().all(Option::is_none) {
        ui.weak("This tileset has no image for this tab.");
        return;
    }
    let rows = ids.len().div_ceil(COLS);
    let key = pal.tileset;
    egui::ScrollArea::vertical().id_salt(("palette", pal.sheet.label(), ts)).auto_shrink(false).show(ui, |ui| {
        let ts = (ui.available_width() / COLS as f32).clamp(16.0, 48.0).floor();
        let size = egui::vec2(ts * COLS as f32, ts * rows as f32);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        crate::inject::record_palette(ui.ctx(), [rect.min.x, rect.min.y], ts);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0f32, Color32::from_gray(40));
        // Draw the tab as a small map holding the ids on one layer.
        let mut data = vec![0i16; COLS * rows * 4];
        for (i, id) in ids.iter().enumerate() {
            data[i] = id.unwrap_or(0);
        }
        let md = MapData { xsize: COLS, ysize: rows, zsize: 4, data: &data };
        let mut layers = Layers::default();
        let scale = ts / 32.0;
        build(&md, flags, 0.0, 0.0, COLS as f32 * 32.0, rows as f32 * 32.0, 0, &mut layers);
        let to_screen = |r: [f32; 4]| {
            egui::Rect::from_min_size(rect.min + egui::vec2(r[0], r[1]) * scale, egui::vec2(r[2], r[3]) * scale)
        };
        let mut batch = Batcher::new(sheets);
        for q in layers.ground.iter().chain(&layers.above) {
            batch.add(q, 0.0, 0.0, &to_screen);
        }
        batch.flush(&painter);
        for (i, id) in ids.iter().enumerate() {
            if id.is_none() {
                let r = to_screen([(i % COLS) as f32 * 32.0, (i / COLS) as f32 * 32.0, 32.0, 32.0]);
                painter.rect_filled(r.shrink(1.0), 0.0f32, Color32::from_gray(24));
            }
        }
        // Separator between the autotiles and A5 on tab A.
        if pal.sheet == Sheet::A {
            let y = rect.min.y + 16.0 * ts;
            painter.line_segment([egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)], Stroke::new(2.0f32, Color32::from_gray(160)));
        }

        // Picking.
        let cell_at = |p: egui::Pos2| {
            let x = ((p.x - rect.min.x) / ts).floor().clamp(0.0, (COLS - 1) as f32) as usize;
            let y = ((p.y - rect.min.y) / ts).floor().clamp(0.0, (rows - 1) as f32) as usize;
            (x, y)
        };
        let (pressed, down, pointer) =
            ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.latest_pos()));
        if pressed && response.hovered() {
            if let Some(p) = pointer {
                pal.drag = Some(cell_at(p));
            }
        }
        if let (Some(start), Some(p)) = (pal.drag, pointer) {
            let end = cell_at(p);
            let r = [start.0.min(end.0), start.1.min(end.1), start.0.max(end.0), start.1.max(end.1)];
            pal.sel = Some((key, pal.sheet, r));
            if !down {
                pal.drag = None;
                let (w, h) = (r[2] - r[0] + 1, r[3] - r[1] + 1);
                let mut brush_ids = Vec::with_capacity(w * h);
                for y in r[1]..=r[3] {
                    for x in r[0]..=r[2] {
                        brush_ids.push(normalize(ids.get(x + y * COLS).copied().flatten().unwrap_or(0)));
                    }
                }
                tools.brush = Brush { w, h, ids: brush_ids, tileset: key };
                layers::retarget(&lm.doc, tools);
                // Picking a tile means "paint with this": leave any tool that
                // would do something else with the next click, the eraser included.
                use crate::tools::Tool;
                if !matches!(tools.tool, Tool::Pencil | Tool::Rect | Tool::Fill) {
                    tools.tool = Tool::Pencil;
                }
            } else {
                ui.ctx().request_repaint();
            }
        }
        if let Some((k, s, r)) = pal.sel {
            if s == pal.sheet && k == key {
                let sel = egui::Rect::from_min_max(
                    rect.min + egui::vec2(r[0] as f32, r[1] as f32) * ts,
                    rect.min + egui::vec2((r[2] + 1) as f32, (r[3] + 1) as f32) * ts,
                );
                painter.rect_stroke(sel, 0.0f32, Stroke::new(2.0f32, Color32::from_rgb(255, 160, 40)));
            }
        }
    });
}

/// Shows and selects the palette cell holding `id` of `tileset` (`None`:
/// the map's own), for brushes set elsewhere.
pub fn highlight(pal: &mut Palette, id: i16, tileset: Option<usize>) {
    pal.tileset = tileset;
    let all = [true; 9];
    for sheet in Sheet::ALL {
        if let Some(i) = cells(sheet, &all).iter().position(|c| c.map(normalize) == Some(normalize(id))) {
            pal.sheet = sheet;
            let (x, y) = (i % COLS, i / COLS);
            pal.sel = Some((tileset, sheet, [x, y, x, y]));
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_contents() {
        let all = [true; 9];
        let a = cells(Sheet::A, &all);
        assert_eq!(a.len(), 256);
        assert_eq!(a[0], Some(2048 + 47));
        assert_eq!(a[5], Some(2048 + 5 * 48 + 3), "A1 waterfall icon");
        assert_eq!(a[16], Some(2816 + 47));
        assert_eq!(a[48], Some(4352 + 15), "A3 wall icon");
        assert_eq!(a[128], Some(1536));
        let b = cells(Sheet::C, &all);
        assert_eq!((b[0], b[255]), (Some(256), Some(511)));
        let mut some = [false; 9];
        some[1] = true;
        let a = cells(Sheet::A, &some);
        assert_eq!(a[0], None);
        assert_eq!(a[16], Some(2816 + 47));
        assert_eq!(a[128], None);
        assert_eq!(describe(2816 + 5), "A2 kind 0 (floor, id 2816)");
        assert_eq!(describe(300), "C #44 (id 300)");
        let mut p = Palette::new(Sheet::A);
        highlight(&mut p, 600, Some(3));
        assert_eq!((p.sheet, p.tileset), (Sheet::D, Some(3)));
        assert_eq!(Sheet::parse("d"), Some(Sheet::D));
    }
}
