//! Extra tile layers in the editor: which table a tool works on, and the
//! Layers list (visibility, select-to-edit, rename, reorder, delete).
//!
//! A brush remembers the tileset its tiles came from. Painting with tiles
//! of the map's own tileset edits the map's table; tiles of any other
//! tileset go to an extra layer of that tileset: the selected one if it
//! matches, else the first one, else a new one (added by the same undo step
//! as the first stroke on it).

use crate::doc::{ExtraLayer, MapDoc};
use crate::tools::{normalize, LayerSel, Target, Tool};
use crate::viewport::{LoadedMap, ToolState};
use eframe::egui;

/// Where a brush tool would paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintOn {
    Table(Target),
    /// An extra layer of this tileset does not exist yet.
    New(usize),
}

/// The tileset a brush's tiles come from, as an id.
pub fn brush_tileset(doc: &MapDoc, tools: &ToolState) -> usize {
    tools.brush.tileset.unwrap_or(doc.map.tileset_id)
}

/// The tool target, or the map's table when it names no layer.
pub fn valid_target(doc: &MapDoc, t: Target) -> Target {
    match t {
        Target::Extra(i) if i < doc.extra.len() => t,
        _ => Target::Map,
    }
}

pub fn paint_target(doc: &MapDoc, tools: &ToolState) -> PaintOn {
    let ts = brush_tileset(doc, tools);
    match valid_target(doc, tools.target) {
        Target::Extra(i) if doc.extra[i].tileset_id == ts => PaintOn::Table(Target::Extra(i)),
        _ if ts == doc.map.tileset_id => PaintOn::Table(Target::Map),
        _ => match doc.extra.iter().position(|l| l.tileset_id == ts) {
            Some(i) => PaintOn::Table(Target::Extra(i)),
            None => PaintOn::New(ts),
        },
    }
}

/// Points the tool target at where the brush paints (after a pick).
pub fn retarget(doc: &MapDoc, tools: &mut ToolState) {
    if let PaintOn::Table(t) = paint_target(doc, tools) {
        tools.target = t;
    }
}

/// The table the current tool edits, adding the extra layer a brush needs
/// (unrecorded; see [`MapDoc::commit_stroke_on`]). `name` names a new layer.
pub fn begin(doc: &mut MapDoc, tools: &mut ToolState, name: impl FnOnce(usize) -> String) -> (Target, Option<Vec<ExtraLayer>>) {
    let brush_tool = matches!(tools.tool, Tool::Pencil | Tool::Rect | Tool::Fill);
    if !brush_tool {
        // Shadows and regions only exist on the map's own table.
        let t = if matches!(tools.tool, Tool::Shadow | Tool::Region) { Target::Map } else { valid_target(doc, tools.target) };
        return (t, None);
    }
    match paint_target(doc, tools) {
        PaintOn::Table(t) => {
            tools.target = t;
            (t, None)
        }
        PaintOn::New(ts) => {
            let (i, before) = doc.push_layer_raw(ts, name(ts));
            tools.target = Target::Extra(i);
            (Target::Extra(i), Some(before))
        }
    }
}

/// What the eyedropper picks at (x, y): with Auto, the topmost visible tile
/// of any layer (extra layers lie above the map's own); otherwise the chosen
/// layer of the current target. Returns the table it came from, the id as a
/// brush id, and the tileset (`None` for the map's own).
pub fn pick(lm: &LoadedMap, layer: LayerSel, target: Target, x: usize, y: usize) -> (Target, i16, Option<usize>) {
    let doc = &lm.doc;
    let ts_of = |t: Target| match t {
        Target::Extra(i) => Some(doc.extra[i].tileset_id).filter(|&ts| ts != doc.map.tileset_id),
        Target::Map => None,
    };
    if layer == LayerSel::Auto {
        for (i, l) in doc.extra.iter().enumerate().rev() {
            if lm.hidden.contains(&l.uid) {
                continue;
            }
            if let Some(z) = (0..3).rev().find(|&z| l.data.get(x, y, z) != 0) {
                let t = Target::Extra(i);
                return (t, normalize(l.data.get(x, y, z)), ts_of(t));
            }
        }
        return (Target::Map, crate::tools::pick(&doc.map.data, layer, x, y), None);
    }
    let t = valid_target(doc, target);
    let id = doc.table(t).map_or(0, |tab| crate::tools::pick(tab, layer, x, y));
    (t, id, ts_of(t))
}

/// Requests from the Layers list.
pub struct ListOut {
    /// Show this tileset in the palette (None: the map's own).
    pub show_tileset: Option<Option<usize>>,
    pub tiles_changed: bool,
}

/// The Layers list: the map's three layers, then the extra layers top
/// first, as the game stacks them. `name_of` labels a tileset id,
/// `label_of` gives the name to show for a layer name (a translation, if any).
pub fn list(
    ui: &mut egui::Ui,
    lm: &mut LoadedMap,
    tools: &mut ToolState,
    name_of: &dyn Fn(usize) -> String,
    label_of: &dyn Fn(&str) -> String,
) -> ListOut {
    let mut out = ListOut { show_tileset: None, tiles_changed: false };
    let target = valid_target(&lm.doc, tools.target);
    let n = lm.doc.extra.len();
    let mut action: Option<(usize, &str)> = None;
    egui::Grid::new(("layers", lm.id)).num_columns(3).spacing([6.0, 2.0]).show(ui, |ui| {
        for i in (0..n).rev() {
            let l = &lm.doc.extra[i];
            let mut shown = !lm.hidden.contains(&l.uid);
            if ui.checkbox(&mut shown, "").on_hover_text("Show in the viewport").changed() {
                if shown {
                    lm.hidden.remove(&l.uid);
                } else {
                    lm.hidden.insert(l.uid);
                }
                out.tiles_changed = true;
            }
            let on = target == Target::Extra(i);
            let label = if l.name.is_empty() { format!("Layer {}", i + 1) } else { label_of(&l.name) };
            let r = ui.selectable_label(on, label).on_hover_text(format!("Extra layer {} — tileset {}", i + 1, name_of(l.tileset_id)));
            if r.clicked() {
                tools.target = Target::Extra(i);
                out.show_tileset = Some(Some(l.tileset_id));
            }
            ui.weak(format!("ts {}", l.tileset_id));
            ui.end_row();
        }
        for z in (0..3).rev() {
            let mut shown = !lm.own_hidden[z];
            if ui.checkbox(&mut shown, "").on_hover_text("Show in the viewport").changed() {
                lm.own_hidden[z] = !shown;
                out.tiles_changed = true;
            }
            let on = target == Target::Map && tools.layer == [LayerSel::L1, LayerSel::L2, LayerSel::L3][z];
            if ui.selectable_label(on, format!("Map layer {}", z + 1)).clicked() {
                tools.target = Target::Map;
                tools.layer = [LayerSel::L1, LayerSel::L2, LayerSel::L3][z];
                out.show_tileset = Some(None);
            }
            ui.weak(if z == 2 { "upper" } else { "lower" });
            ui.end_row();
        }
    });
    if let Target::Extra(i) = target {
        ui.horizontal(|ui| {
            let mut name = lm.doc.extra[i].name.clone();
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(120.0));
            if r.changed() {
                lm.doc.rename_layer(i, name);
            }
            if r.lost_focus() {
                lm.doc.seal();
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(i + 1 < n, egui::Button::new("Up")).on_hover_text("Draw above the next layer").clicked() {
                action = Some((i, "up"));
            }
            if ui.add_enabled(i > 0, egui::Button::new("Down")).clicked() {
                action = Some((i, "down"));
            }
            if ui.button("Delete").on_hover_text("Remove this layer (undoable)").clicked() {
                action = Some((i, "delete"));
            }
        });
    } else if n == 0 {
        ui.weak("Pick a tile from another tileset to add a layer.");
    }
    match action {
        Some((i, "up")) | Some((i, "down")) => {
            if let Some(j) = lm.doc.move_layer(i, action.map(|a| a.1) == Some("up")) {
                tools.target = Target::Extra(j);
                out.tiles_changed = true;
            }
        }
        Some((i, _)) => {
            lm.doc.delete_layer(i);
            tools.target = Target::Map;
            out.tiles_changed = true;
        }
        None => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::synthetic_map;
    use crate::tools::{Brush, Painter, Stroke};

    fn doc() -> MapDoc {
        MapDoc::new(7, synthetic_map(), &mut Vec::new()).unwrap()
    }

    /// Paints `id` of tileset `ts` at (x, y) as the viewport does.
    fn paint(d: &mut MapDoc, tools: &mut ToolState, ts: Option<usize>, id: i16, x: usize, y: usize) -> Target {
        tools.tool = Tool::Pencil;
        tools.brush = Brush::single_from(id, ts);
        let (t, created) = begin(d, tools, |ts| format!("ts{ts}"));
        let mut s = Stroke::default();
        let mut p = Painter::new(d.table_mut(t).unwrap(), &mut s);
        p.stamp(&tools.brush, tools.layer, x, y);
        p.finish();
        d.commit_stroke_on(t, &s, created);
        t
    }

    #[test]
    fn foreign_tiles_go_to_extra_layers() {
        let mut d = doc();
        let mut tools = ToolState::default();
        // Own tileset (1): the map's table.
        assert_eq!(paint(&mut d, &mut tools, None, 5, 0, 0), Target::Map);
        assert_eq!(d.map.data.get(0, 0, 2), 5);
        // Tileset 4: a new layer, created with the stroke as one step.
        assert_eq!(paint(&mut d, &mut tools, Some(4), 2816, 1, 1), Target::Extra(0));
        assert_eq!(d.extra.len(), 1);
        assert_eq!((d.extra[0].tileset_id, d.extra[0].name.as_str()), (4, "ts4"));
        assert_eq!(d.extra[0].data.get(1, 1, 0), 2816 + 46, "autotile shaped on its own layer");
        // Same tileset again: same layer; another tileset: another layer.
        assert_eq!(paint(&mut d, &mut tools, Some(4), 2816, 2, 1), Target::Extra(0));
        assert_eq!(d.extra[0].data.get(1, 1, 0), 2816 + 43, "joined with its neighbour");
        assert_eq!(paint(&mut d, &mut tools, Some(9), 7, 3, 2), Target::Extra(1));
        // Tileset 1 named explicitly is the map's own.
        assert_eq!(paint(&mut d, &mut tools, Some(1), 6, 3, 2), Target::Map);
        assert_eq!(d.map.data.get(3, 2, 2), 6);
        // A chosen layer of the right tileset wins over the first one.
        let second = d.add_layer(4, "second".into());
        tools.target = Target::Extra(second);
        assert_eq!(paint(&mut d, &mut tools, Some(4), 9, 0, 2), Target::Extra(second));

        // Undo everything step by step.
        for _ in 0..5 {
            assert_eq!(d.undo(), Some(true));
        }
        assert_eq!(d.extra.len(), 1);
        assert_eq!(d.extra[0].data.get(1, 1, 0), 2816 + 46, "back to the single tile");
        d.undo();
        assert!(d.extra.is_empty(), "creating the layer was part of the first stroke");
        d.undo();
        assert_eq!(d.map.data.get(0, 0, 2), 0);
        assert!(!d.dirty());
        for _ in 0..7 {
            assert_eq!(d.redo(), Some(true));
        }
        assert_eq!(d.redo(), None);
        assert_eq!(d.extra.len(), 3);
        assert_eq!(d.extra[2].data.get(0, 2, 2), 9);
        assert_eq!(d.extra[1].tileset_id, 9);
    }

    #[test]
    fn empty_stroke_leaves_no_layer() {
        let mut d = doc();
        let mut tools = ToolState::default();
        tools.tool = Tool::Pencil;
        tools.brush = Brush::single_from(5, Some(3));
        let (t, created) = begin(&mut d, &mut tools, |_| String::new());
        assert_eq!(d.extra.len(), 1);
        assert!(!d.commit_stroke_on(t, &Stroke::default(), created));
        assert!(d.extra.is_empty());
        assert!(!d.can_undo());
    }

    #[test]
    fn eraser_fill_and_pick_on_extra_layers() {
        let mut d = doc();
        let mut tools = ToolState::default();
        paint(&mut d, &mut tools, Some(4), 300, 1, 1);
        // Fill the rest of the extra layer's upper layer with a B tile.
        tools.tool = Tool::Fill;
        tools.brush = Brush::single_from(301, Some(4));
        let (t, created) = begin(&mut d, &mut tools, |_| String::new());
        assert_eq!(t, Target::Extra(0));
        let mut s = Stroke::default();
        let mut p = Painter::new(d.table_mut(t).unwrap(), &mut s);
        p.flood(&tools.brush, LayerSel::Auto, 0, 0);
        p.finish();
        d.commit_stroke_on(t, &s, created);
        assert_eq!(d.extra[0].data.data[2 * 12..].iter().filter(|&&v| v == 301).count(), 11);
        assert_eq!(d.map.data.data.iter().filter(|&&v| v != 0).count(), 0, "the map's table is untouched");
        // Eraser on the selected extra layer.
        tools.tool = Tool::Eraser;
        let (t, created) = begin(&mut d, &mut tools, |_| String::new());
        assert_eq!((t, created.is_none()), (Target::Extra(0), true));
        let mut s = Stroke::default();
        let mut p = Painter::new(d.table_mut(t).unwrap(), &mut s);
        p.erase(LayerSel::Auto, 1, 1);
        p.finish();
        d.commit_stroke_on(t, &s, None);
        assert_eq!(d.extra[0].data.get(1, 1, 2), 0);
        d.undo();
        assert_eq!(d.extra[0].data.get(1, 1, 2), 300);
        // Shadows and regions stay on the map.
        tools.tool = Tool::Region;
        assert_eq!(begin(&mut d, &mut tools, |_| String::new()).0, Target::Map);
    }

    #[test]
    fn layer_list_edits_undo() {
        let mut d = doc();
        let a = d.add_layer(2, "a".into());
        let b = d.add_layer(3, "b".into());
        d.extra[b].data.data[0] = 5; // as if painted
        for name in ["c", "cd", "cde"] {
            d.rename_layer(a, name.into());
        }
        assert_eq!(d.extra[a].name, "cde");
        d.undo();
        assert_eq!(d.extra[a].name, "a", "typing a name is one step");
        assert_eq!(d.move_layer(0, true), Some(1));
        assert_eq!(d.extra[1].name, "a");
        d.delete_layer(0);
        assert_eq!(d.extra.len(), 1);
        let uid = d.extra[0].uid;
        d.undo();
        d.undo();
        assert_eq!(d.extra.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(d.extra[1].data.data[0], 5);
        assert!(d.extra.iter().any(|l| l.uid == uid), "identity survives undo");
    }

    #[test]
    fn sidecar_round_trip_through_doc() {
        let mut d = doc();
        let mut tools = ToolState::default();
        paint(&mut d, &mut tools, Some(4), 2816, 1, 1);
        d.rename_layer(0, "Forest".into());
        assert!(d.layers_changed());
        assert!(!d.map_changed());
        let bytes = d.layers_file().to_bytes();
        let file = rgx_formats::layers::LayerFile::parse(&bytes).unwrap();
        let mut e = doc();
        let mut warn = Vec::new();
        e.load_layers(&file, &mut warn);
        assert!(warn.is_empty());
        assert!(!e.layers_changed());
        assert_eq!(e.extra[0].name, "Forest");
        assert_eq!(e.extra[0].data, d.extra[0].data);
        // A file for another map size is fitted.
        let mut small = file.clone();
        small.width = 2;
        small.height = 1;
        small.layers[0].tiles = vec![1, 2, 3, 4, 5, 6];
        e.load_layers(&small, &mut warn);
        assert_eq!(warn.len(), 1);
        assert_eq!((e.extra[0].data.get(1, 0, 0), e.extra[0].data.get(1, 0, 2), e.extra[0].data.get(2, 0, 0)), (2, 6, 0));
    }
}
