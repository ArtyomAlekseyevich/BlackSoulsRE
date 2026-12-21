//! A map's music: the BGM and BGS it starts when the player enters
//! (`@autoplay_bgm`/`@bgm`, `@autoplay_bgs`/`@bgs`), with a picker in the
//! Details panel and a preview player.

use crate::cmdui::{self, Assets};
use crate::doc::MapDoc;
use eframe::egui::{self, RichText, Ui};
use rgx_formats::marshal::Value;
use std::sync::Arc;

/// Which of a map's two tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    Bgm,
    Bgs,
}

impl Track {
    pub const ALL: [Track; 2] = [Track::Bgm, Track::Bgs];

    fn ivar(self) -> &'static str {
        match self {
            Track::Bgm => "@bgm",
            Track::Bgs => "@bgs",
        }
    }

    fn autoplay(self) -> &'static str {
        match self {
            Track::Bgm => "@autoplay_bgm",
            Track::Bgs => "@autoplay_bgs",
        }
    }

    fn class(self) -> &'static str {
        match self {
            Track::Bgm => "RPG::BGM",
            Track::Bgs => "RPG::BGS",
        }
    }

    /// The folder its files live in, lower case, as the file list is matched.
    pub fn folder(self) -> &'static str {
        match self {
            Track::Bgm => "audio/bgm",
            Track::Bgs => "audio/bgs",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Track::Bgm => "Music",
            Track::Bgs => "Ambience",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Track::Bgm => "Background music (BGM) started when the player enters this map",
            Track::Bgs => "Background sound (BGS: rain, wind...) started when the player enters this map",
        }
    }

    fn files(self, assets: &Assets) -> &[String] {
        match self {
            Track::Bgm => &assets.bgm,
            Track::Bgs => &assets.bgs,
        }
    }
}

/// What a map does with one track on entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Play {
    /// Autoplay off: whatever was playing goes on.
    Keep,
    /// Autoplay on with no file: stops what was playing.
    Silence,
    File { name: String, volume: i64, pitch: i64 },
}

/// The track's setting on `doc`.
pub fn get(doc: &MapDoc, t: Track) -> Play {
    let on = matches!(doc.prop(t.autoplay()), Some(Value::Bool(true)));
    let obj = doc.prop(t.ivar());
    let name = obj.and_then(|o| o.ivar("@name")).and_then(Value::as_bytes).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let int = |n: &str, d: i64| obj.and_then(|o| o.ivar(n)).and_then(Value::as_int).unwrap_or(d);
    match (on, name.is_empty()) {
        (false, _) => Play::Keep,
        (true, true) => Play::Silence,
        (true, false) => Play::File { name, volume: int("@volume", 100), pitch: int("@pitch", 100) },
    }
}

/// Sets the track on `doc` as one undo step. `merge` joins consecutive
/// changes with the same key (a volume drag); `None` starts a new step.
pub fn set(doc: &mut MapDoc, t: Track, play: &Play, merge: Option<String>) {
    let mut obj = match doc.prop(t.ivar()) {
        Some(o @ Value::Object { .. }) => o.clone(),
        _ => Value::Object {
            class: t.class().into(),
            ivars: vec![
                ("@name".into(), Value::Str(Vec::new())),
                ("@volume".into(), Value::Int(100)),
                ("@pitch".into(), Value::Int(100)),
            ],
        },
    };
    let on = match play {
        Play::Keep => false,
        Play::Silence => {
            obj.set_ivar("@name", Value::Str(Vec::new()));
            true
        }
        Play::File { name, volume, pitch } => {
            obj.set_ivar("@name", Value::Str(name.clone().into_bytes()));
            obj.set_ivar("@volume", Value::Int((*volume).clamp(0, 100)));
            obj.set_ivar("@pitch", Value::Int((*pitch).clamp(50, 150)));
            true
        }
    };
    // Both fields as one step, so a single undo puts the track back. With
    // autoplay off the file is left as it was, as the original editor does.
    let mut fields = vec![(t.autoplay(), Value::Bool(on))];
    if on {
        fields.push((t.ivar(), obj));
    }
    if merge.is_none() {
        doc.seal();
    }
    doc.set_props(&fields, merge);
}

/// The preview player, opened on first use.
#[derive(Default)]
pub struct Preview {
    audio: Option<rgx_audio::Audio>,
    /// What plays on each track: (file name, volume, pitch).
    playing: [Option<(String, i64, i64)>; 2],
}

impl Preview {
    pub fn is_playing(&self, t: Track, name: &str) -> bool {
        self.playing[t as usize].as_ref().is_some_and(|(n, _, _)| n == name)
    }

    fn play(&mut self, t: Track, name: &str, volume: i64, pitch: i64, bytes: Vec<u8>) {
        let audio = self.audio.get_or_insert_with(rgx_audio::Audio::new);
        let bytes: Arc<[u8]> = bytes.into();
        let key = format!("{}/{name}", t.folder());
        let (v, p) = (volume.clamp(0, 100) as u32, pitch.clamp(50, 150) as u32);
        match t {
            Track::Bgm => audio.bgm_play(&key, bytes, v, p, 0.0),
            Track::Bgs => audio.bgs_play(&key, bytes, v, p, 0.0),
        }
        self.playing[t as usize] = Some((name.to_string(), volume, pitch));
    }

    pub fn stop(&mut self, t: Track) {
        if let Some(a) = &mut self.audio {
            match t {
                Track::Bgm => a.bgm_stop(),
                Track::Bgs => a.bgs_stop(),
            }
        }
        self.playing[t as usize] = None;
    }

    pub fn stop_all(&mut self) {
        Track::ALL.into_iter().for_each(|t| self.stop(t));
    }
}

/// The map's "Audio on entry" section: per track, a searchable picker
/// (keep what plays / silence / a file), a preview button, volume and
/// pitch. `read(track, name)` returns a file's bytes for the preview.
pub fn section(ui: &mut Ui, doc: &mut MapDoc, assets: &Assets, preview: &mut Preview, read: &dyn Fn(Track, &str) -> Option<Vec<u8>>, log: &mut Vec<String>) {
    for t in Track::ALL {
        ui.push_id(t as u8, |ui| track_row(ui, doc, t, assets, preview, read, log));
    }
}

fn track_row(ui: &mut Ui, doc: &mut MapDoc, t: Track, assets: &Assets, preview: &mut Preview, read: &dyn Fn(Track, &str) -> Option<Vec<u8>>, log: &mut Vec<String>) {
    const LABEL_W: f32 = 64.0;
    const KEEP: &str = "(Keep what is playing)";
    const SILENCE: &str = "(Silence)";
    let cur = get(doc, t);
    let files = t.files(assets);
    // A narrow panel puts the label above the picker instead of beside it.
    let narrow = ui.available_width() < LABEL_W + 190.0;
    if narrow {
        ui.label(t.label()).on_hover_text(t.hint());
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if !narrow {
            let size = egui::vec2(LABEL_W, ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(LABEL_W);
                ui.label(t.label()).on_hover_text(t.hint());
            });
        }
        let mut items: Vec<(String, Option<String>)> = vec![
            (KEEP.into(), Some("Entering this map leaves this track as it is".into())),
            (SILENCE.into(), Some("Entering this map stops this track".into())),
        ];
        items.extend(files.iter().map(|f| (f.clone(), None)));
        let (shown, sel) = match &cur {
            Play::Keep => (KEEP.to_string(), Some(0)),
            Play::Silence => (SILENCE.to_string(), Some(1)),
            Play::File { name, .. } => match files.iter().position(|f| f == name) {
                Some(k) => (name.clone(), Some(k + 2)),
                None => (format!("{name} (missing)"), None),
            },
        };
        // The picker takes what the preview button leaves.
        let room = ui.spacing().interact_size.y + 4.0 + 4.0;
        let size = egui::vec2((ui.available_width() - room).max(60.0), ui.spacing().interact_size.y);
        let picked = ui
            .allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_max_width(size.x);
                cmdui::search_popup(ui, egui::Id::new(("music-pick", doc.id, t as u8)), &shown, &items, sel)
            })
            .inner;
        if let Some(k) = picked {
            let play = match k {
                0 => Play::Keep,
                1 => Play::Silence,
                k => {
                    let (volume, pitch) = match &cur {
                        Play::File { volume, pitch, .. } => (*volume, *pitch),
                        _ => (100, 100),
                    };
                    Play::File { name: files[k - 2].clone(), volume, pitch }
                }
            };
            set(doc, t, &play, None);
            // A playing preview follows the pick.
            if preview.playing[t as usize].is_some() {
                match &play {
                    Play::File { name, volume, pitch } => match read(t, name) {
                        Some(b) => preview.play(t, name, *volume, *pitch, b),
                        None => preview.stop(t),
                    },
                    _ => preview.stop(t),
                }
            }
        }
        let side = egui::vec2(ui.spacing().interact_size.y + 4.0, 0.0);
        match &cur {
            Play::File { name, volume, pitch } => {
                let on = preview.is_playing(t, name);
                let mut b = egui::Button::new(if on { "⏹" } else { "▶" }).min_size(side);
                if on {
                    b = b.fill(ui.visuals().selection.bg_fill);
                }
                if ui.add(b).on_hover_text(if on { "Stop listening" } else { "Listen to this track" }).clicked() {
                    if on {
                        preview.stop(t);
                    } else {
                        match read(t, name) {
                            Some(bytes) => preview.play(t, name, *volume, *pitch, bytes),
                            None => log.push(format!("No file for {} {name:?}", t.class())),
                        }
                    }
                }
            }
            _ => {
                ui.add_enabled(false, egui::Button::new("▶").min_size(side));
            }
        }
    });
    let Play::File { name, volume, pitch } = &cur else { return };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if !narrow {
            ui.add_space(LABEL_W + 4.0);
        }
        let (mut v, mut p) = (*volume, *pitch);
        let weak = ui.visuals().weak_text_color();
        ui.label(RichText::new("Vol").color(weak));
        let rv = ui.add(egui::DragValue::new(&mut v).range(0..=100).suffix("%")).on_hover_text("Volume, 0-100");
        ui.label(RichText::new("Pitch").color(weak));
        let rp = ui.add(egui::DragValue::new(&mut p).range(50..=150).suffix("%")).on_hover_text("Pitch (playback speed), 50-150");
        if rv.changed() || rp.changed() {
            set(doc, t, &Play::File { name: name.clone(), volume: v, pitch: p }, Some(format!("music-{t:?}-mix")));
            // A playing preview follows; the same file only changes volume and pitch.
            if preview.is_playing(t, name) {
                if let Some(b) = read(t, name) {
                    preview.play(t, name, v, p, b);
                }
            }
        }
        if rv.drag_stopped() || rp.drag_stopped() || rv.lost_focus() || rp.lost_focus() {
            doc.seal();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::synthetic_map;

    #[test]
    fn pick_undo_and_save() {
        let mut doc = MapDoc::new(1, synthetic_map(), &mut Vec::new()).unwrap();
        assert_eq!(get(&doc, Track::Bgm), Play::Keep);
        let play = Play::File { name: "Field1".into(), volume: 80, pitch: 100 };
        set(&mut doc, Track::Bgm, &play, None);
        assert_eq!(get(&doc, Track::Bgm), play);
        assert!(doc.dirty());
        // Written to the map object.
        let v = doc.to_value();
        assert_eq!(v.ivar("@autoplay_bgm"), Some(&Value::Bool(true)));
        assert_eq!(v.ivar("@bgm").and_then(|b| b.ivar("@name")), Some(&Value::Str(b"Field1".to_vec())));
        // Volume drags merge into one step; the pick is another.
        for vol in [70, 60, 50] {
            set(&mut doc, Track::Bgm, &Play::File { name: "Field1".into(), volume: vol, pitch: 100 }, Some("mix".into()));
        }
        doc.undo();
        assert_eq!(get(&doc, Track::Bgm), play);
        doc.undo();
        assert_eq!(get(&doc, Track::Bgm), Play::Keep);
        assert!(!doc.dirty());
        assert!(!doc.map_changed());
        doc.redo();
        assert_eq!(get(&doc, Track::Bgm), play);
    }

    #[test]
    fn silence_and_keep() {
        let mut doc = MapDoc::new(1, synthetic_map(), &mut Vec::new()).unwrap();
        set(&mut doc, Track::Bgs, &Play::Silence, None);
        assert_eq!(get(&doc, Track::Bgs), Play::Silence);
        set(&mut doc, Track::Bgs, &Play::Keep, None);
        assert_eq!(get(&doc, Track::Bgs), Play::Keep);
        assert_eq!(doc.to_value().ivar("@autoplay_bgs"), Some(&Value::Bool(false)));
    }
}
