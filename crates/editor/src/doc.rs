//! An open map as an editable document: the loaded `RPG::Map` value tree,
//! the parsed view the editor draws from, and the undo history.
//!
//! The value tree is kept as loaded and only patched on save (the `@data`
//! table bytes and the `@events` hash), so every field the editor does not
//! understand is written back unchanged.

use crate::rpg::{self, Event, Map, Table};
use crate::tools::{Stroke, Target};
use rgx_core::lights::LightFile;
use rgx_formats::layers::{self, Layer, LayerFile};
use rgx_formats::marshal::{self, Value};
use std::sync::atomic::{AtomicU64, Ordering};

/// An extra tile layer: tiles of any tileset, stored beside the map in
/// `Data/MapNNN.layers` and drawn above the map's own layers.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraLayer {
    /// Editor-only identity that survives undo (for visibility toggles).
    pub uid: u64,
    pub tileset_id: usize,
    pub name: String,
    /// Map-sized table with three tile layers (z 0, 1 lower, 2 upper).
    pub data: Table,
}

static NEXT_UID: AtomicU64 = AtomicU64::new(1);

impl ExtraLayer {
    pub fn new(tileset_id: usize, name: String, width: usize, height: usize) -> ExtraLayer {
        ExtraLayer {
            uid: NEXT_UID.fetch_add(1, Ordering::Relaxed),
            tileset_id,
            name,
            data: Table { xsize: width, ysize: height, zsize: 3, data: vec![0; width * height * 3] },
        }
    }
}

/// One undoable step.
#[derive(Debug, Clone)]
pub enum Edit {
    /// (flat table index, old value, new value).
    Tiles(Vec<(usize, i16, i16)>),
    /// An event replaced, added (`before` is None) or removed (`after` is None).
    Event {
        id: u32,
        before: Option<Value>,
        after: Option<Value>,
        /// Consecutive edits with the same key merge into one step (typing
        /// into a field, dragging a number).
        merge: Option<String>,
    },
    /// Tile changes on extra layer `layer`, as in `Tiles`.
    ExtraTiles { layer: usize, cells: Vec<(usize, i16, i16)> },
    /// The extra layers added, removed, renamed or reordered.
    Layers { before: Vec<ExtraLayer>, after: Vec<ExtraLayer>, merge: Option<String> },
    /// The map's light file changed (lights added, moved, removed, settings).
    Lights { before: Box<LightFile>, after: Box<LightFile>, merge: Option<String> },
    /// Map-wide fields (`@bgm`, `@autoplay_bgm`, ...) set, as (name,
    /// override) where `None` is the value as loaded.
    Props { before: Vec<(String, Option<Value>)>, after: Vec<(String, Option<Value>)>, merge: Option<String> },
    /// Several edits as one step, applied in order (undone in reverse).
    Group(Vec<Edit>),
}

impl Edit {
    /// Whether undoing or redoing this changes what tiles are shown.
    fn touches_tiles(&self) -> bool {
        match self {
            Edit::Tiles(_) | Edit::ExtraTiles { .. } | Edit::Layers { .. } => true,
            Edit::Event { .. } | Edit::Lights { .. } | Edit::Props { .. } => false,
            Edit::Group(list) => list.iter().any(Edit::touches_tiles),
        }
    }
}

struct Step {
    edit: Edit,
    serial: u64,
}

pub struct MapDoc {
    pub id: u32,
    /// The map object as loaded (never edited directly).
    source: Value,
    /// Dimension count from the original `@data` header.
    table_dims: i32,
    /// Parsed view: tile table (edited in place) and events.
    pub map: Map,
    /// `@events` as (key, event object) in the file's order.
    events: Vec<(Value, Value)>,
    /// Extra layers, bottom to top.
    pub extra: Vec<ExtraLayer>,
    /// The extra layers as loaded, to tell whether the sidecar changed.
    extra_loaded: Vec<ExtraLayer>,
    /// The map's lights (`Lights/MapNNN.toml`), as edited.
    pub lights: LightFile,
    /// The lights as loaded or last saved, to tell whether the file changed.
    lights_loaded: LightFile,
    /// Map-wide fields set in the editor, patched over `source` on save.
    props: Vec<(String, Value)>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    next_serial: u64,
    saved_serial: u64,
    /// Set when the history changed in a way a merge must not continue.
    seal: bool,
}

impl MapDoc {
    pub fn new(id: u32, source: Value, warn: &mut Vec<String>) -> Result<MapDoc, String> {
        let map = rpg::parse_map(&source, warn)?;
        let table_dims = match source.ivar("@data") {
            Some(Value::UserData { data, .. }) if data.len() >= 4 => i32::from_le_bytes([data[0], data[1], data[2], data[3]]),
            _ => 3,
        };
        let events = match source.ivar("@events") {
            Some(Value::Hash(pairs)) => pairs.clone(),
            _ => Vec::new(),
        };
        Ok(MapDoc {
            id,
            source,
            table_dims,
            map,
            events,
            extra: Vec::new(),
            extra_loaded: Vec::new(),
            lights: LightFile::default(),
            lights_loaded: LightFile::default(),
            props: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            next_serial: 1,
            saved_serial: 0,
            seal: false,
        })
    }

    fn current_serial(&self) -> u64 {
        self.undo.last().map_or(0, |s| s.serial)
    }

    pub fn dirty(&self) -> bool {
        self.current_serial() != self.saved_serial
    }

    pub fn mark_saved(&mut self) {
        self.saved_serial = self.current_serial();
        self.seal = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    // ---- map-wide fields

    /// A map-wide field (an instance variable of the map object, as
    /// `"@bgm"`), as edited.
    pub fn prop(&self, name: &str) -> Option<&Value> {
        self.props.iter().find(|(n, _)| n == name).map(|(_, v)| v).or_else(|| self.source.ivar(name))
    }

    fn put_prop(&mut self, name: &str, v: Option<Value>) {
        self.props.retain(|(n, _)| n != name);
        if let Some(v) = v {
            self.props.push((name.to_string(), v));
        }
    }

    /// Records and applies a change to map-wide fields as one step; `merge`
    /// as for [`MapDoc::change_event`].
    pub fn set_props(&mut self, fields: &[(&str, Value)], merge: Option<String>) {
        if fields.iter().all(|(n, v)| self.prop(n) == Some(v)) {
            return;
        }
        let over = |d: &MapDoc, n: &str| d.props.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let before: Vec<(String, Option<Value>)> = fields.iter().map(|(n, _)| (n.to_string(), over(self, n))).collect();
        // Back to the loaded value: drop the override instead of keeping a copy.
        let after: Vec<(String, Option<Value>)> =
            fields.iter().map(|(n, v)| (n.to_string(), (self.source.ivar(n) != Some(v)).then(|| v.clone()))).collect();
        for (n, v) in &after {
            self.put_prop(n, v.clone());
        }
        if let (Some(key), false) = (&merge, self.seal) {
            if let Some(Step { edit: Edit::Props { after: pafter, merge: Some(pk), .. }, .. }) = self.undo.last_mut() {
                let same_fields = pafter.len() == after.len() && pafter.iter().zip(&after).all(|(a, b)| a.0 == b.0);
                if pk == key && same_fields {
                    *pafter = after;
                    self.redo.clear();
                    return;
                }
            }
        }
        self.push(Edit::Props { before, after, merge });
    }

    // ---- events

    /// The stored object of an event.
    pub fn event_value(&self, id: u32) -> Option<&Value> {
        self.events.iter().find(|(k, _)| k.as_int() == Some(id as i64)).map(|(_, v)| v)
    }

    pub fn event(&self, id: u32) -> Option<&Event> {
        self.map.events.iter().find(|e| e.id == id)
    }

    /// Replaces, adds or removes an event without touching the history.
    fn put_event(&mut self, id: u32, v: Option<Value>) {
        let pos = self.events.iter().position(|(k, _)| k.as_int() == Some(id as i64));
        match (pos, v) {
            (Some(i), Some(v)) => self.events[i].1 = v,
            (Some(i), None) => {
                self.events.remove(i);
            }
            (None, Some(v)) => self.events.push((Value::Int(id as i64), v)),
            (None, None) => {}
        }
        self.reparse_events();
    }

    fn reparse_events(&mut self) {
        let mut events: Vec<Event> = self.events.iter().filter_map(|(k, e)| rpg::parse_event(k.as_int(), e)).collect();
        events.sort_by_key(|e| e.id);
        self.map.events = events;
    }

    /// Records and applies a change to one event. `merge` joins it with the
    /// previous step when that step has the same key.
    pub fn change_event(&mut self, id: u32, after: Option<Value>, merge: Option<String>) {
        let before = self.event_value(id).cloned();
        if before == after {
            return;
        }
        self.put_event(id, after.clone());
        if let (Some(key), false) = (&merge, self.seal) {
            if let Some(Step { edit: Edit::Event { id: pid, after: pafter, merge: Some(pk), .. }, .. }) = self.undo.last_mut() {
                if *pid == id && pk == key {
                    *pafter = after;
                    self.redo.clear();
                    return;
                }
            }
        }
        self.push(Edit::Event { id, before, after, merge });
    }

    /// Edits an event's object in place through a closure.
    pub fn modify_event(&mut self, id: u32, merge: Option<String>, f: impl FnOnce(&mut Value)) {
        let Some(mut v) = self.event_value(id).cloned() else { return };
        f(&mut v);
        self.change_event(id, Some(v), merge);
    }

    pub fn move_event(&mut self, id: u32, x: i32, y: i32) {
        self.modify_event(id, None, |v| {
            v.set_ivar("@x", Value::Int(x as i64));
            v.set_ivar("@y", Value::Int(y as i64));
        });
    }

    pub fn delete_event(&mut self, id: u32) {
        if self.event_value(id).is_some() {
            self.change_event(id, None, None);
        }
    }

    /// Copies an event under the next free id at (x, y). Returns the new id.
    pub fn duplicate_event(&mut self, id: u32, x: i32, y: i32) -> Option<u32> {
        let mut v = self.event_value(id)?.clone();
        let new_id = self.events.iter().filter_map(|(k, _)| k.as_int()).max().unwrap_or(0).max(0) as u32 + 1;
        v.set_ivar("@id", Value::Int(new_id as i64));
        v.set_ivar("@x", Value::Int(x as i64));
        v.set_ivar("@y", Value::Int(y as i64));
        self.change_event(new_id, Some(v), None);
        Some(new_id)
    }

    // ---- tiles

    /// Records a finished stroke on the map's own table.
    #[cfg(test)]
    pub fn commit_stroke(&mut self, stroke: &Stroke) -> bool {
        self.commit_stroke_on(Target::Map, stroke, None)
    }

    /// The table a tile tool edits.
    pub fn table_mut(&mut self, target: Target) -> Option<&mut Table> {
        match target {
            Target::Map => Some(&mut self.map.data),
            Target::Extra(i) => self.extra.get_mut(i).map(|l| &mut l.data),
        }
    }

    pub fn table(&self, target: Target) -> Option<&Table> {
        match target {
            Target::Map => Some(&self.map.data),
            Target::Extra(i) => self.extra.get(i).map(|l| &l.data),
        }
    }

    /// Records a finished stroke on any table. `created` is the list of
    /// extra layers from before the stroke when the stroke's layer was added
    /// for it (with [`MapDoc::push_layer_raw`]): adding it becomes part of the
    /// same undo step, and a stroke that changed nothing takes it away again.
    pub fn commit_stroke_on(&mut self, target: Target, stroke: &Stroke, created: Option<Vec<ExtraLayer>>) -> bool {
        let Some(table) = self.table(target) else { return false };
        let changes = stroke.changes(table);
        let tiles = match target {
            Target::Map => Edit::Tiles(changes.clone()),
            Target::Extra(layer) => Edit::ExtraTiles { layer, cells: changes.clone() },
        };
        match created {
            Some(before) => {
                if changes.is_empty() {
                    self.extra = before;
                    return false;
                }
                // The layers as they were right after adding the empty one.
                let mut after = self.extra.clone();
                if let Target::Extra(i) = target {
                    if let Some(l) = after.get_mut(i) {
                        l.data.data.iter_mut().for_each(|v| *v = 0);
                    }
                }
                self.push(Edit::Group(vec![Edit::Layers { before, after, merge: None }, tiles]));
            }
            None => {
                if changes.is_empty() {
                    return false;
                }
                self.push(tiles);
            }
        }
        true
    }

    /// Adds an empty extra layer on top without recording it; returns its
    /// index and the layers from before (for [`MapDoc::commit_stroke_on`]).
    pub fn push_layer_raw(&mut self, tileset_id: usize, name: String) -> (usize, Vec<ExtraLayer>) {
        let before = self.extra.clone();
        self.extra.push(ExtraLayer::new(tileset_id, name, self.map.width, self.map.height));
        (self.extra.len() - 1, before)
    }

    /// Replaces the extra layers as one undo step (`merge` as for events).
    pub fn set_layers(&mut self, after: Vec<ExtraLayer>, merge: Option<String>) {
        if after == self.extra {
            return;
        }
        let before = std::mem::replace(&mut self.extra, after.clone());
        if let (Some(key), false) = (&merge, self.seal) {
            if let Some(Step { edit: Edit::Layers { after: pafter, merge: Some(pk), .. }, .. }) = self.undo.last_mut() {
                if pk == key {
                    *pafter = after;
                    self.redo.clear();
                    return;
                }
            }
        }
        self.push(Edit::Layers { before, after, merge });
    }

    pub fn add_layer(&mut self, tileset_id: usize, name: String) -> usize {
        let mut list = self.extra.clone();
        list.push(ExtraLayer::new(tileset_id, name, self.map.width, self.map.height));
        self.set_layers(list, None);
        self.extra.len() - 1
    }

    pub fn delete_layer(&mut self, i: usize) {
        if i < self.extra.len() {
            let mut list = self.extra.clone();
            list.remove(i);
            self.set_layers(list, None);
        }
    }

    pub fn rename_layer(&mut self, i: usize, name: String) {
        if let Some(l) = self.extra.get(i) {
            let mut list = self.extra.clone();
            list[i].name = name;
            let key = format!("layer-name:{}", l.uid);
            self.set_layers(list, Some(key));
        }
    }

    /// Moves layer `i` one place up (`up`) or down in the drawing order.
    pub fn move_layer(&mut self, i: usize, up: bool) -> Option<usize> {
        let j = if up { i + 1 } else { i.checked_sub(1)? };
        if j >= self.extra.len() || i >= self.extra.len() {
            return None;
        }
        let mut list = self.extra.clone();
        list.swap(i, j);
        self.set_layers(list, None);
        Some(j)
    }

    /// Loads the extra layers from a layers file without touching the
    /// history. Layers made for another map size are cropped or padded.
    pub fn load_layers(&mut self, file: &LayerFile, warn: &mut Vec<String>) {
        let (w, h) = (self.map.width, self.map.height);
        if (file.width, file.height) != (w, h) {
            warn.push(format!("layers were made for a {}x{} map, the map is {w}x{h}; fitted", file.width, file.height));
        }
        self.extra = file
            .layers
            .iter()
            .map(|l| {
                let mut e = ExtraLayer::new(l.tileset_id as usize, l.name.clone(), w, h);
                e.data.data = layers::fit(&l.tiles, file.width, file.height, w, h);
                e
            })
            .collect();
        self.extra_loaded = self.extra.clone();
    }

    /// The extra layers as a layers file.
    pub fn layers_file(&self) -> LayerFile {
        LayerFile {
            width: self.map.width,
            height: self.map.height,
            layers: self
                .extra
                .iter()
                .map(|l| Layer { tileset_id: l.tileset_id as u32, name: l.name.clone(), tiles: l.data.data.clone() })
                .collect(),
        }
    }

    /// Whether the extra layers differ from what was loaded (uids aside).
    #[cfg(test)]
    pub fn layers_changed(&self) -> bool {
        self.extra.len() != self.extra_loaded.len()
            || self.extra.iter().zip(&self.extra_loaded).any(|(a, b)| a.tileset_id != b.tileset_id || a.name != b.name || a.data != b.data)
    }

    // ---- lights

    /// Sets the light file from disk without touching the history.
    pub fn load_lights(&mut self, file: LightFile) {
        self.lights = file.clone();
        self.lights_loaded = file;
    }

    /// Whether the lights differ from what was loaded or last saved.
    pub fn lights_changed(&self) -> bool {
        self.lights != self.lights_loaded
    }

    /// Call once the light file was written: what is in memory is on disk.
    pub fn lights_saved(&mut self) {
        self.lights_loaded = self.lights.clone();
    }

    /// Replaces the light file as one undo step. Consecutive changes with
    /// the same `merge` key (a drag, a slider) become one step.
    pub fn set_lights(&mut self, after: LightFile, merge: Option<String>) {
        if after == self.lights {
            return;
        }
        let before = std::mem::replace(&mut self.lights, after.clone());
        if let (Some(key), false) = (&merge, self.seal) {
            if let Some(Step { edit: Edit::Lights { after: pafter, merge: Some(pk), .. }, .. }) = self.undo.last_mut() {
                if pk == key {
                    **pafter = after;
                    self.redo.clear();
                    return;
                }
            }
        }
        self.push(Edit::Lights { before: Box::new(before), after: Box::new(after), merge });
    }

    /// Changes the lights through a closure (see [`MapDoc::set_lights`]).
    pub fn edit_lights(&mut self, merge: Option<String>, f: impl FnOnce(&mut LightFile)) {
        let mut l = self.lights.clone();
        f(&mut l);
        self.set_lights(l, merge);
    }

    /// Ends a merging run of light edits (after a drag or slider let go).
    pub fn seal_lights(&mut self) {
        if matches!(self.undo.last(), Some(Step { edit: Edit::Lights { .. }, .. })) {
            self.seal = true;
        }
    }

    /// Whether the map object itself differs from what was loaded.
    pub fn map_changed(&self) -> bool {
        self.to_value() != self.source
    }

    // ---- history

    fn push(&mut self, edit: Edit) {
        let serial = self.next_serial;
        self.next_serial += 1;
        self.undo.push(Step { edit, serial });
        self.redo.clear();
        self.seal = false;
    }

    /// Stops the next event change from merging into the last step.
    pub fn seal(&mut self) {
        self.seal = true;
    }

    fn apply(&mut self, edit: &Edit, forward: bool) {
        match edit {
            Edit::Tiles(cells) => {
                for &(i, old, new) in cells {
                    if let Some(slot) = self.map.data.data.get_mut(i) {
                        *slot = if forward { new } else { old };
                    }
                }
            }
            Edit::Event { id, before, after, .. } => {
                let v = if forward { after.clone() } else { before.clone() };
                self.put_event(*id, v);
            }
            Edit::ExtraTiles { layer, cells } => {
                if let Some(l) = self.extra.get_mut(*layer) {
                    for &(i, old, new) in cells {
                        if let Some(slot) = l.data.data.get_mut(i) {
                            *slot = if forward { new } else { old };
                        }
                    }
                }
            }
            Edit::Layers { before, after, .. } => {
                self.extra = if forward { after.clone() } else { before.clone() };
            }
            Edit::Lights { before, after, .. } => {
                self.lights = if forward { (**after).clone() } else { (**before).clone() };
            }
            Edit::Props { before, after, .. } => {
                for (n, v) in if forward { after } else { before } {
                    self.put_prop(n, v.clone());
                }
            }
            Edit::Group(list) => {
                if forward {
                    list.iter().for_each(|e| self.apply(e, true));
                } else {
                    list.iter().rev().for_each(|e| self.apply(e, false));
                }
            }
        }
    }

    /// Undoes one step; returns whether tiles changed (`Some(true)`),
    /// events changed (`Some(false)`), or nothing was undone.
    pub fn undo(&mut self) -> Option<bool> {
        let step = self.undo.pop()?;
        self.apply(&step.edit, false);
        let tiles = step.edit.touches_tiles();
        self.redo.push(step);
        self.seal = true;
        Some(tiles)
    }

    pub fn redo(&mut self) -> Option<bool> {
        let step = self.redo.pop()?;
        self.apply(&step.edit, true);
        let tiles = step.edit.touches_tiles();
        self.undo.push(step);
        self.seal = true;
        Some(tiles)
    }

    // ---- saving

    /// The map object with the editor's changes patched in.
    pub fn to_value(&self) -> Value {
        let mut v = self.source.clone();
        let original_table = rpg::table_of(self.source.ivar("@data")).ok();
        if original_table.as_ref() != Some(&self.map.data) {
            v.set_ivar("@data", Value::UserData { class: "Table".into(), data: self.map.data.to_bytes(self.table_dims) });
        }
        let original_events = match self.source.ivar("@events") {
            Some(Value::Hash(pairs)) => Some(pairs),
            _ => None,
        };
        if original_events != Some(&self.events) {
            v.set_ivar("@events", Value::Hash(self.events.clone()));
        }
        for (name, value) in &self.props {
            v.set_ivar(name, value.clone());
        }
        v
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        marshal::dump(&self.to_value())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::autotile::kind_base;
    use crate::tools::{Brush, LayerSel, Painter};

    pub fn obj(class: &str, ivars: Vec<(&str, Value)>) -> Value {
        Value::Object { class: class.into(), ivars: ivars.into_iter().map(|(k, v)| (k.to_string(), v)).collect() }
    }

    pub fn synthetic_map() -> Value {
        let mut table = Vec::new();
        for v in [3i32, 4, 3, 4, 48] {
            table.extend_from_slice(&v.to_le_bytes());
        }
        table.extend(std::iter::repeat_n(0u8, 96));
        let page = obj(
            "RPG::Event::Page",
            vec![
                ("@trigger", Value::Int(0)),
                ("@through", Value::Bool(false)),
                ("@list", Value::Array(vec![obj("RPG::EventCommand", vec![("@code", Value::Int(0)), ("@indent", Value::Int(0)), ("@parameters", Value::Array(vec![]))])])),
                ("@unknown_extra", Value::Str("keep me".into())),
            ],
        );
        let ev = |id: i64, x: i64| {
            obj(
                "RPG::Event",
                vec![
                    ("@id", Value::Int(id)),
                    ("@name", Value::Str(format!("EV{id:03}").into_bytes())),
                    ("@x", Value::Int(x)),
                    ("@y", Value::Int(1)),
                    ("@pages", Value::Array(vec![page.clone()])),
                ],
            )
        };
        obj(
            "RPG::Map",
            vec![
                ("@display_name", Value::Str("Somewhere".into())),
                ("@tileset_id", Value::Int(1)),
                ("@width", Value::Int(4)),
                ("@height", Value::Int(3)),
                ("@bgm", obj("RPG::BGM", vec![("@name", Value::Str(vec![0xff, 0x00])), ("@volume", Value::Int(100))])),
                ("@note", Value::Str("note".into())),
                ("@data", Value::UserData { class: "Table".into(), data: table }),
                ("@events", Value::Hash(vec![(Value::Int(2), ev(2, 1)), (Value::Int(1), ev(1, 0))])),
            ],
        )
    }

    fn doc() -> MapDoc {
        MapDoc::new(7, synthetic_map(), &mut Vec::new()).unwrap()
    }

    #[test]
    fn unchanged_map_saves_identically() {
        let d = doc();
        assert!(!d.dirty());
        assert_eq!(d.to_value(), synthetic_map());
        assert_eq!(marshal::load(&d.to_bytes()).unwrap(), synthetic_map());
    }

    #[test]
    fn patch_and_round_trip() {
        let mut d = doc();
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut d.map.data, &mut s);
        p.stamp(&Brush::single(kind_base(16)), LayerSel::Auto, 1, 1);
        p.finish();
        assert!(d.commit_stroke(&s));
        d.move_event(2, 3, 2);
        d.modify_event(1, None, |v| {
            v.set_ivar("@name", Value::Str("renamed".into()));
        });
        assert!(d.dirty());
        let back = marshal::load(&d.to_bytes()).unwrap();
        let mut warn = Vec::new();
        let m = rpg::parse_map(&back, &mut warn).unwrap();
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(m.data.get(1, 1, 0), kind_base(16) + 46);
        assert_eq!(m.data, d.map.data);
        let e2 = m.events.iter().find(|e| e.id == 2).unwrap();
        assert_eq!((e2.x, e2.y), (3, 2));
        assert_eq!(m.events.iter().find(|e| e.id == 1).unwrap().name, "renamed");
        // Untouched fields survive exactly, in order.
        let orig = synthetic_map();
        for name in ["@display_name", "@tileset_id", "@bgm", "@note"] {
            assert_eq!(back.ivar(name), orig.ivar(name), "{name}");
        }
        let Some(Value::Hash(pairs)) = back.ivar("@events") else { panic!() };
        assert_eq!(pairs.iter().map(|(k, _)| k.as_int().unwrap()).collect::<Vec<_>>(), vec![2, 1]);
        let page = &pairs[0].1.ivar("@pages").unwrap().as_array().unwrap()[0];
        assert_eq!(page.ivar("@unknown_extra"), Some(&Value::Str("keep me".into())));
        if let (Value::Object { ivars: a, .. }, Value::Object { ivars: b, .. }) = (&back, &orig) {
            let names = |v: &Vec<(String, Value)>| v.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
            assert_eq!(names(a), names(b));
        }
    }

    #[test]
    fn undo_redo_strokes_and_events() {
        let mut d = doc();
        let before = d.map.data.clone();
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut d.map.data, &mut s);
        p.rect(&Brush::single(kind_base(16)), LayerSel::Auto, (0, 0), (2, 1));
        p.finish();
        d.commit_stroke(&s);
        let painted = d.map.data.clone();
        d.move_event(1, 2, 2);
        assert_eq!(d.undo(), Some(false));
        assert_eq!(d.event(1).map(|e| (e.x, e.y)), Some((0, 1)));
        assert_eq!(d.undo(), Some(true));
        assert_eq!(d.map.data, before);
        assert!(!d.dirty());
        assert_eq!(d.undo(), None);
        assert_eq!(d.redo(), Some(true));
        assert_eq!(d.map.data, painted);
        assert_eq!(d.redo(), Some(false));
        assert_eq!(d.event(1).map(|e| (e.x, e.y)), Some((2, 2)));
        assert_eq!(d.redo(), None);
        d.mark_saved();
        assert!(!d.dirty());
        d.undo();
        assert!(d.dirty());
        d.redo();
        assert!(!d.dirty());
        // A new edit after an undo drops the redo branch.
        d.undo();
        d.move_event(2, 0, 0);
        assert!(!d.can_redo());
    }

    #[test]
    fn merged_event_edits_are_one_step() {
        let mut d = doc();
        for name in ["a", "ab", "abc"] {
            d.modify_event(1, Some("1:name".into()), |v| {
                v.set_ivar("@name", Value::Str(name.into()));
            });
        }
        assert_eq!(d.event(1).unwrap().name, "abc");
        d.undo();
        assert_eq!(d.event(1).unwrap().name, "EV001");
        assert!(!d.can_undo());
    }

    #[test]
    fn delete_and_duplicate() {
        let mut d = doc();
        let new = d.duplicate_event(2, 3, 0).unwrap();
        assert_eq!(new, 3);
        assert_eq!(d.event(3).map(|e| (e.x, e.y, e.name.as_str())), Some((3, 0, "EV002")));
        d.delete_event(1);
        assert!(d.event(1).is_none());
        let back = marshal::load(&d.to_bytes()).unwrap();
        let Some(Value::Hash(pairs)) = back.ivar("@events") else { panic!() };
        assert_eq!(pairs.iter().map(|(k, _)| k.as_int().unwrap()).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(pairs[1].1.ivar("@id"), Some(&Value::Int(3)));
        d.undo();
        d.undo();
        assert_eq!(d.to_value(), synthetic_map());
    }
}
