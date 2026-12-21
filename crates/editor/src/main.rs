// A release build on Windows opens no console window beside the editor.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! The editor shell: dockable Viewport, Outliner, Details, Tileset palette,
//! Content Browser and Output Log panels over the same layered file system
//! the player uses.
//!
//! Usage: rgx-editor [game-dir] [--map <id>] [--event <id>] [--view x,y,zoom]
//!        [--shot <file.png>] [--tool <name>] [--theme dark|light] [--palette A|B|C|D|E] [--tileset <id>]
//!        [--mod <name>] [--script "<ops>"] [--input "<steps>"]
//!
//!        rgx-editor [game-dir] --render <out.png> --map <id> [--area x,y,w,h]
//!        [--scale S] [--unlit] [--frame N] [--lights <file.toml>] [--marks]
//!        [--player x,y]
//!
//! `--render` draws a map to a PNG with the game's renderer and exits,
//! without opening a window (see `preview::render`): the whole map or
//! `--area` (tiles), at `--scale` pixels per map pixel, `--unlit` for the
//! map without its lighting, `--lights` to try a light file that is not in
//! a mod, `--marks` for a labelled tile grid with lights and windows
//! marked, `--player` to draw the player there (the starting party's
//! leader) with the lights that follow it.
//!
//! `--input` drives the window with scripted mouse and keyboard input and
//! saves screenshots along the way (see `inject.rs`); it is for testing.
//!
//! Mods are read from the subfolders of `./mods`, in name order. Saving
//! writes `./mods/<mod>/Data/MapNNN.rvdata2` (mod `editor` unless `--mod`
//! says otherwise), and beside it the map's extra layers
//! (`Data/MapNNN.layers`) and lights (`Lights/MapNNN.toml`, see
//! `lightui.rs`); the game folder is never written. `--map` opens with
//! that map selected; `--shot` saves a screenshot of the window once the map
//! has rendered (after `--script` ran), then exits; `--view` centres the
//! first map on a tile at a zoom factor instead of fitting it. `--script`
//! runs editing ops on the opened map (see `script.rs`).

mod autotile;
mod cmdedit;
mod cmdtext;
mod cmdui;
mod commands;
mod doc;
mod graphic;
mod inject;
mod keys;
mod layers;
mod lights;
mod lightsel;
mod lightui;
mod music;
mod outline;
mod palette;
mod play;
mod preview;
mod rpg;
mod script;
mod theme;
mod tools;
mod translate;
mod view;
mod viewport;
mod watch;

use doc::MapDoc;
use eframe::egui;
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use palette::{Palette, Sheet};
use rgx_core::vfs::{ArchiveSource, Context, DirSource, Resolved, Vfs};
use rgx_formats::archive::Archive;
use rgx_formats::layers::LayerFile;
use rgx_formats::marshal::{self, Value};
use rpg::{MapInfo, Tileset, TreeRow};
use script::Op;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tools::{LayerSel, Painter, Stroke, Target, Tool};
use viewport::{LoadedMap, Tex, ToolState, ViewOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Viewport,
    Outliner,
    Details,
    Palette,
    Content,
    Log,
    Commands,
}

impl Tab {
    const ALL: [Tab; 7] = [Tab::Viewport, Tab::Outliner, Tab::Details, Tab::Palette, Tab::Content, Tab::Log, Tab::Commands];

    fn name(self) -> &'static str {
        match self {
            Tab::Viewport => "Viewport",
            Tab::Outliner => "Outliner",
            Tab::Details => "Details",
            Tab::Palette => "Tileset",
            Tab::Content => "Content Browser",
            Tab::Log => "Output Log",
            Tab::Commands => "Event Commands",
        }
    }
}

/// Which selection the Details panel describes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Focus {
    Map,
    File,
}

/// A question waiting for a click.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Confirm {
    /// Delete the mod's copy of this map and reload the original.
    Revert(u32),
    /// Close the editor although maps have unsaved changes.
    Quit,
}

pub const DEFAULT_MOD: &str = "editor";

struct State {
    game_dir: Option<PathBuf>,
    mods_dir: PathBuf,
    /// Mod folder saves go to (under `mods_dir`).
    mod_name: String,
    vfs: Vfs,
    files: Vec<(String, Resolved)>,
    /// Map ids found as `Data/MapNNN.rvdata2`.
    maps: Vec<u32>,
    /// From `Data/MapInfos.rvdata2`; empty when it is missing or unreadable.
    map_infos: Vec<MapInfo>,
    tree: Vec<TreeRow>,
    collapsed: HashSet<u32>,
    tilesets: Option<Vec<Option<Tileset>>>,
    filter: String,
    selected: Option<usize>,
    current_map: Option<u32>,
    /// Open maps by id: the current one plus any with unsaved changes.
    open: HashMap<u32, LoadedMap>,
    /// Applied to the next map that loads (from `--view`).
    initial_view: Option<([f32; 2], f32)>,
    /// Map id whose load failed, so it is not retried every frame.
    failed_map: Option<u32>,
    selected_event: Option<u32>,
    /// Scroll the Outliner to the current map for this many more frames
    /// (a few, as the first frames' layout is not final).
    reveal_map: u8,
    focus: Focus,
    view: ViewOptions,
    tools: ToolState,
    palette: Palette,
    preview: Option<(usize, Option<Tex>)>,
    log: Vec<String>,
    /// `--script` ops, run once the current map has loaded.
    script: Option<Vec<Op>>,
    running: Option<play::Running>,
    confirm: Option<Confirm>,
    allow_close: bool,
    /// Display translations for names, and whether to show them.
    tr: translate::Table,
    show_tr: bool,
    /// Event command editing: selection, clipboard, dialogs.
    cmd: cmdui::CmdUi,
    /// Names for command descriptions and pickers.
    cmd_db: cmdtext::Db,
    /// Audio and face file names for the command dialogs.
    assets: cmdui::Assets,
    /// Character sheet names for the graphic picker.
    char_names: Vec<String>,
    /// The open event graphic picker.
    graphic: Option<graphic::Picker>,
    /// The player's start (map, x, y) from System.rvdata2.
    start: Option<(u32, i32, i32)>,
    /// Outliner search text and how it lists maps (kept for the session).
    map_search: String,
    map_sort: outline::MapSort,
    /// Maps in game progression order with their area and depth, once
    /// worked out; `progression_job` while it is being worked out.
    progression: Option<Vec<outline::Placed>>,
    progression_job: Option<std::thread::JoinHandle<Vec<outline::Placed>>>,
    /// Plays a map's music from the Details panel.
    music: music::Preview,
}

/// `name` as the editor should label it: translated when a translation
/// exists and translations are on.
fn shown_name(tr: &translate::Table, on: bool, name: &str) -> String {
    match tr.get(name).filter(|_| on) {
        Some(t) => t.to_string(),
        None => name.to_string(),
    }
}

fn map_id(path: &str) -> Option<u32> {
    let p = path.to_lowercase();
    p.strip_prefix("data/map")?.strip_suffix(".rvdata2")?.parse().ok()
}

fn is_image(path: &str) -> bool {
    let p = path.to_lowercase();
    viewport::IMAGE_EXTS.iter().any(|e| p.ends_with(&format!(".{e}")))
}

/// Where a mod keeps its copy of a map.
fn mod_map_path(mods_dir: &Path, mod_name: &str, id: u32) -> PathBuf {
    mods_dir.join(mod_name).join("Data").join(format!("Map{id:03}.rvdata2"))
}

/// Where a mod keeps a map's extra layers.
fn mod_layers_path(mods_dir: &Path, mod_name: &str, id: u32) -> PathBuf {
    mods_dir.join(mod_name).join("Data").join(format!("Map{id:03}.layers"))
}

/// Where a mod keeps a map's lights.
fn mod_lights_path(mods_dir: &Path, mod_name: &str, id: u32) -> PathBuf {
    mods_dir.join(mod_name).join(rgx_core::lights::file_name(id))
}

/// The logical path of a map's extra layers.
fn layers_path(id: u32) -> String {
    format!("Data/Map{id:03}.layers")
}

/// Mod names are single plain folder names.
fn valid_mod_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
}

/// Writes a file through a temporary sibling so a failed write never
/// leaves a truncated map behind.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

impl State {
    fn open(game_dir: Option<PathBuf>, mod_name: String) -> Self {
        let mut state = State {
            game_dir,
            mods_dir: PathBuf::from("mods"),
            mod_name,
            vfs: Vfs::new(),
            files: Vec::new(),
            maps: Vec::new(),
            map_infos: Vec::new(),
            tree: Vec::new(),
            collapsed: HashSet::new(),
            tilesets: None,
            filter: String::new(),
            selected: None,
            current_map: None,
            open: HashMap::new(),
            initial_view: None,
            failed_map: None,
            selected_event: None,
            reveal_map: 0,
            focus: Focus::Map,
            view: ViewOptions::default(),
            tools: ToolState::default(),
            palette: Palette::new(Sheet::A),
            preview: None,
            log: Vec::new(),
            script: None,
            running: None,
            confirm: None,
            allow_close: false,
            tr: translate::Table::default(),
            show_tr: true,
            cmd: cmdui::CmdUi::default(),
            cmd_db: cmdtext::Db::default(),
            assets: cmdui::Assets::default(),
            music: music::Preview::default(),
            char_names: Vec::new(),
            graphic: None,
            start: None,
            map_search: String::new(),
            map_sort: outline::MapSort::default(),
            progression: None,
            progression_job: None,
        };
        if state.game_dir.is_none() {
            state.log.push("No game folder chosen. Start with: rgx-editor <game-dir>".into());
        }
        state.mount(true);
        state.load_map_infos();
        state.load_start();
        state.tr = translate::Table::load(&state.vfs, &state.files);
        state.load_cmd_db();
        if state.tr.len() > 0 {
            state.log.push(format!("Translations: {} entries", state.tr.len()));
        }
        state
    }

    /// (Re)builds the file system: game archive, game folder, then mods.
    /// Called again after saving or reverting so new mod files are seen.
    fn mount(&mut self, verbose: bool) {
        let mut vfs = Vfs::new();
        let mut log = Vec::new();
        let home = self.mods_dir.parent().unwrap_or(Path::new("."));
        mount_rtp(&mut vfs, home, &mut log);
        if let Some(dir) = &self.game_dir {
            mount_game(&mut vfs, dir, &mut log);
        }
        mount_mods(&mut vfs, &self.mods_dir, &self.mod_name, &mut log);
        self.vfs = vfs;
        self.files = self.vfs.entries();
        self.assets = cmdui::Assets::from_paths(self.files.iter().map(|(p, _)| p.as_str()));
        self.char_names = graphic::character_names(self.files.iter().map(|(p, _)| p.as_str()));
        let mut maps: Vec<u32> = self.files.iter().filter_map(|(p, _)| map_id(p)).collect();
        maps.sort_unstable();
        self.maps = maps;
        self.selected = None;
        self.preview = None;
        // Saved maps may lead elsewhere now; worked out again when next shown.
        self.progression = None;
        self.progression_job = None;
        if verbose {
            self.log.extend(log);
            self.log.push(format!("{} files visible, {} maps", self.files.len(), self.maps.len()));
        }
    }

    fn cur(&self) -> Option<&LoadedMap> {
        self.open.get(&self.current_map?)
    }

    fn cur_mut(&mut self) -> Option<&mut LoadedMap> {
        self.open.get_mut(&self.current_map?)
    }

    fn dirty_maps(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.open.iter().filter(|(_, lm)| lm.doc.dirty()).map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids
    }

    /// Reads and decodes a data file, logging any failure.
    fn read_data(&mut self, path: &str) -> Option<marshal::Value> {
        let Some(r) = self.vfs.resolve(path, &[], Context::default()) else {
            self.log.push(format!("{path} not found"));
            return None;
        };
        let bytes = match self.vfs.read(&r) {
            Ok(b) => b,
            Err(e) => {
                self.log.push(format!("Could not read {path}: {e}"));
                return None;
            }
        };
        match marshal::load(&bytes) {
            Ok(v) => Some(v),
            Err(e) => {
                self.log.push(format!("Could not decode {path}: {e}"));
                None
            }
        }
    }

    fn load_map_infos(&mut self) {
        if self.game_dir.is_none() {
            return;
        }
        let Some(v) = self.read_data("Data/MapInfos.rvdata2") else {
            self.log.push("Map tree unavailable; listing maps by id".into());
            return;
        };
        let mut warn = Vec::new();
        match rpg::parse_map_infos(&v, &mut warn) {
            Ok(infos) => {
                self.tree = rpg::map_tree(&infos);
                self.log.push(format!("Map tree: {} entries", infos.len()));
                self.map_infos = infos;
            }
            Err(e) => self.log.push(format!("MapInfos: {e}; listing maps by id")),
        }
        self.log.extend(warn.into_iter().map(|w| format!("MapInfos: {w}")));
    }

    /// The player's start position, where lights following the player are
    /// previewed on the start map.
    fn load_start(&mut self) {
        if self.game_dir.is_none() {
            return;
        }
        let Some(v) = self.read_data("Data/System.rvdata2") else { return };
        let int = |k: &str| v.ivar(k).and_then(Value::as_int);
        if let (Some(m), Some(x), Some(y)) = (int("@start_map_id"), int("@start_x"), int("@start_y")) {
            self.start = Some((m as u32, x as i32, y as i32));
        }
        // The starting party, and what its leader looks like.
        let party: Vec<i64> = v.ivar("@party_members").and_then(Value::as_array).unwrap_or(&[]).iter().filter_map(Value::as_int).collect();
        let actors = party.first().and_then(|_| self.read_data("Data/Actors.rvdata2"));
        let leader = party.first().and_then(|id| actors.as_ref()?.as_array()?.get(usize::try_from(*id).ok()?)).and_then(|a| {
            let name = rpg::text(a.ivar("@character_name"));
            (!name.is_empty()).then(|| (name, a.ivar("@character_index").and_then(Value::as_int).unwrap_or(0) as i32))
        });
        rpg::set_new_game(rpg::NewGame { party, leader });
    }

    /// Loads the names event command lines refer to (switches, items, ...).
    fn load_cmd_db(&mut self) {
        if self.game_dir.is_none() {
            return;
        }
        let maps: Vec<(u32, String)> = self.map_infos.iter().map(|m| (m.id, m.name.clone())).collect();
        let mut missing = Vec::new();
        let vfs = &self.vfs;
        let mut read = |path: &str| -> Option<Value> {
            let r = vfs.resolve(path, &[], Context::default());
            let v = r.and_then(|r| vfs.read(&r).ok()).and_then(|b| marshal::load(&b).ok());
            if v.is_none() {
                missing.push(path.to_string());
            }
            v
        };
        self.cmd_db = cmdtext::Db::load(&mut read, &maps);
        if !missing.is_empty() {
            self.log.push(format!("Command names unavailable from: {}", missing.join(", ")));
        }
    }

    fn tileset(&mut self, id: usize) -> Option<Tileset> {
        if self.tilesets.is_none() {
            let list = match self.read_data("Data/Tilesets.rvdata2") {
                Some(v) => {
                    let mut warn = Vec::new();
                    let list = rpg::parse_tilesets(&v, &mut warn);
                    self.log.extend(warn.into_iter().map(|w| format!("Tilesets: {w}")));
                    list
                }
                None => Vec::new(),
            };
            self.tilesets = Some(list);
        }
        self.tilesets.as_ref()?.get(id)?.clone()
    }

    /// Every tileset as (id, "id: name"), names translated when that is on.
    fn tileset_choices(&mut self) -> Vec<(usize, String)> {
        self.tileset(0);
        let (tr, on) = (&self.tr, self.show_tr);
        self.tilesets
            .iter()
            .flatten()
            .enumerate()
            .filter_map(|(id, t)| Some((id, format!("{id}: {}", shown_name(tr, on, &t.as_ref()?.name)))))
            .collect()
    }

    /// Loads what the current map needs to show this frame: the tilesets
    /// of its extra layers and the palette's, and its events' sheets.
    fn prepare(&mut self, ctx: &egui::Context) {
        let Some(id) = self.current_map else { return };
        let Some(lm) = self.open.get(&id) else { return };
        let mut want: Vec<usize> = lm.doc.extra.iter().map(|l| l.tileset_id).collect();
        want.extend(self.palette.tileset);
        want.retain(|t| *t != lm.doc.map.tileset_id && !lm.foreign.contains_key(t));
        want.dedup();
        let names: Vec<String> = lm
            .doc
            .map
            .events
            .iter()
            .flat_map(|e| e.pages.first().into_iter().chain(e.start_page()))
            .map(|p| p.graphic.character_name.clone())
            .chain(lm.doc.lights.lights.iter().filter_map(|l| Some(l.sprite.as_ref()?.name.clone())))
            .chain(rpg::new_game().leader.filter(|_| lm.lit.start_map).map(|l| l.0))
            .filter(|n| !n.is_empty() && !lm.chars.contains_key(n))
            .collect();
        if want.is_empty() && names.is_empty() {
            return;
        }
        let sets: Vec<(usize, Option<Tileset>)> = want.into_iter().map(|t| (t, self.tileset(t))).collect();
        let Some(lm) = self.open.get_mut(&id) else { return };
        for (t, ts) in sets {
            lm.ensure_tileset(ctx, &self.vfs, t, ts, &mut self.log);
        }
        for n in names {
            lm.ensure_char(ctx, &self.vfs, &n, &mut self.log);
        }
    }

    /// Loads the current map if it is not open yet.
    fn sync_loaded_map(&mut self, ctx: &egui::Context) {
        let Some(id) = self.current_map else { return };
        if self.open.contains_key(&id) || self.failed_map == Some(id) {
            return;
        }
        let Some((doc, had_lights, lights)) = self.load_doc(id) else {
            self.failed_map = Some(id);
            return;
        };
        let tileset = self.tileset(doc.map.tileset_id);
        let mut lm = LoadedMap::load(ctx, &self.vfs, doc, tileset, &mut self.log);
        lm.tiles_changed();
        lm.lit.had_file = had_lights;
        lm.lit.file_error = lights.error;
        lm.lit.player = match self.start {
            Some((m, x, y)) if m == id => [x as f32, y as f32],
            _ => [0.0, 0.0],
        };
        lm.lit.start_map = self.start.is_some_and(|s| s.0 == id);
        lm.initial_view = self.initial_view.take();
        self.open.insert(id, lm);
    }

    /// Reads a map with its extra layers and lights from the file system;
    /// also whether it has a usable light file, and what was wrong with
    /// it. Problems go to the log.
    fn load_doc(&mut self, id: u32) -> Option<(MapDoc, bool, LightNotes)> {
        let path = format!("Data/Map{id:03}.rvdata2");
        let v = self.read_data(&path)?;
        let mut warn = Vec::new();
        let doc = match MapDoc::new(id, v, &mut warn) {
            Ok(d) => d,
            Err(e) => {
                self.log.push(format!("{path}: {e}"));
                return None;
            }
        };
        self.log.extend(warn.into_iter().map(|w| format!("{path}: {w}")));
        let mut doc = doc;
        let layers_path = layers_path(id);
        if let Some(r) = self.vfs.resolve(&layers_path, &[], Context::default()) {
            match self.vfs.read(&r).map_err(|e| e.to_string()).and_then(|b| LayerFile::parse(&b)) {
                Ok(file) => {
                    let mut warn = Vec::new();
                    doc.load_layers(&file, &mut warn);
                    self.log.extend(warn.into_iter().map(|w| format!("{layers_path}: {w}")));
                    self.log.push(format!("{layers_path}: {} extra layer(s) from {}", doc.extra.len(), self.vfs.layer_name(&r)));
                }
                Err(e) => self.log.push(format!("{layers_path}: {e}; extra layers not loaded")),
            }
        }
        let lights_path = rgx_core::lights::file_name(id);
        let mut had_lights = false;
        let mut notes = LightNotes::default();
        if let Some(r) = self.vfs.resolve(&lights_path, &[], Context::default()) {
            match self.vfs.read(&r).map(|b| String::from_utf8_lossy(&b).into_owned()) {
                Ok(text) => match rgx_core::lights::parse(&text) {
                    Ok((file, problems)) => {
                        notes.problems = problems.into_iter().map(|p| format!("{lights_path}: {p}")).collect();
                        self.log.extend(notes.problems.iter().cloned());
                        self.log.push(format!(
                            "{lights_path}: {} light(s), {} graphic rule(s) from {}",
                            file.lights.len(),
                            file.graphics.len(),
                            self.vfs.layer_name(&r)
                        ));
                        doc.load_lights(file);
                        had_lights = true;
                    }
                    Err(e) => notes.error = Some(e),
                },
                Err(e) => notes.error = Some(e.to_string()),
            }
            if let Some(e) = &mut notes.error {
                *e = format!("{lights_path} could not be read: {}; the map is shown unlit", e.trim());
                self.log.push(e.clone());
            }
        }
        let from = self.vfs.resolve(&path, &[], Context::default()).map(|r| self.vfs.layer_name(&r).to_string());
        self.log.push(format!(
            "Loaded map {id:03} from {}: {}x{}, tileset {}, {} events",
            from.unwrap_or_default(),
            doc.map.width,
            doc.map.height,
            doc.map.tileset_id,
            doc.map.events.len()
        ));
        Some((doc, had_lights, notes))
    }

    /// `--render`: draws a map to a PNG without opening a window. Returns
    /// the line to print.
    fn render(&mut self, id: u32, args: &preview::RenderArgs) -> Result<String, String> {
        let seen = self.log.len();
        let Some((doc, had_lights, lights)) = self.load_doc(id) else {
            return Err(self.log[seen..].last().cloned().unwrap_or_else(|| format!("map {id:03} could not be loaded")));
        };
        // The map's own light file matters unless another one replaces it.
        if args.lights.is_none() {
            for p in &lights.problems {
                eprintln!("{p}");
            }
            if let Some(e) = lights.error {
                return Err(e.trim_end_matches("; the map is shown unlit").to_string());
            }
        }
        let mut ids: Vec<usize> = std::iter::once(doc.map.tileset_id).chain(doc.extra.iter().map(|l| l.tileset_id)).collect();
        ids.sort_unstable();
        ids.dedup();
        let tilesets: Vec<(usize, Option<Tileset>)> = ids.into_iter().map(|t| (t, self.tileset(t))).collect();
        let (line, problems) = preview::render(&self.vfs, doc, had_lights, &tilesets, args)?;
        for p in problems {
            eprintln!("{p}");
        }
        Ok(line)
    }

    fn select_map(&mut self, id: u32) {
        if self.current_map != Some(id) {
            self.music.stop_all();
            self.selected_event = None;
            self.tools.light.sel.clear();
            self.failed_map = None;
            if let Some(prev) = self.current_map {
                match self.open.get(&prev) {
                    Some(lm) if lm.doc.dirty() => self.log.push(format!(
                        "Map {prev:03} has unsaved changes; they stay in memory (Ctrl+S on that map, or File > Save all)."
                    )),
                    Some(_) => {
                        self.open.remove(&prev);
                    }
                    None => {}
                }
            }
        }
        self.current_map = Some(id);
        self.focus = Focus::Map;
    }

    // ---- saving

    fn save_map(&mut self, id: u32) -> bool {
        if !valid_mod_name(&self.mod_name) {
            self.log.push(format!("Not saving: {:?} is not a usable mod folder name", self.mod_name));
            return false;
        }
        let below = self.layers_below(id);
        let lights_below = self.provided_below(&rgx_core::lights::file_name(id));
        let lights_above = self.provided_above(&rgx_core::lights::file_name(id));
        let Some(lm) = self.open.get_mut(&id) else { return false };
        let path = mod_map_path(&self.mods_dir, &self.mod_name, id);
        let side = mod_layers_path(&self.mods_dir, &self.mod_name, id);
        // The map file is only copied into the mod once the map itself has
        // changed (or the mod already holds a copy to keep up to date).
        if lm.doc.map_changed() || path.is_file() {
            if let Err(e) = write_atomic(&path, &lm.doc.to_bytes()) {
                self.log.push(format!("Could not save map {id:03} to {}: {e}", path.display()));
                return false;
            }
            self.log.push(format!("Saved map {id:03} to {}", path.display()));
        }
        // Lights: written only when changed; with nothing left the mod's file
        // goes (or stays, empty, to hide one below it).
        if lm.doc.lights_changed() {
            let lpath = mod_lights_path(&self.mods_dir, &self.mod_name, id);
            match lights::save(&lpath, &lm.doc.lights, lights_below) {
                Ok(msg) => {
                    self.log.extend(msg);
                    lm.doc.lights_saved();
                    if let Some(other) = lights_above {
                        self.log.push(format!(
                            "Note: mod {other} also has {} and is loaded after {}, so the game uses its lights for map {id:03}",
                            rgx_core::lights::file_name(id),
                            self.mod_name
                        ));
                    }
                }
                Err(e) => {
                    self.log.push(format!("Could not save the lights of map {id:03} to {}: {e}", lpath.display()));
                    return false;
                }
            }
        }
        // Extra layers go beside it; with none left, the mod's file goes,
        // unless something below the mod would then provide layers again.
        let result = if !lm.doc.extra.is_empty() || (side.is_file() && below) {
            write_atomic(&side, &lm.doc.layers_file().to_bytes()).map(|()| format!("Saved {} extra layer(s) to {}", lm.doc.extra.len(), side.display()))
        } else if side.is_file() {
            std::fs::remove_file(&side).map(|()| format!("Deleted {} (no extra layers left)", side.display()))
        } else {
            Ok(String::new())
        };
        match result {
            Ok(msg) => {
                if !msg.is_empty() {
                    self.log.push(msg);
                }
                lm.doc.mark_saved();
                true
            }
            Err(e) => {
                self.log.push(format!("Could not save the extra layers of map {id:03} to {}: {e}", side.display()));
                false
            }
        }
    }

    /// Whether the game or another mod has a layers file for this map.
    fn layers_below(&self, id: u32) -> bool {
        self.provided_below(&layers_path(id))
    }

    /// Whether the game or another mod has the file at this relative path.
    fn provided_below(&self, rel: &str) -> bool {
        let in_game = self.game_dir.as_ref().is_some_and(|d| d.join(rel).is_file());
        let in_mods = rgx_core::mods::active(&self.mods_dir)
            .into_iter()
            .any(|m| m.name != self.mod_name && m.dir.join(rel).is_file());
        in_game || in_mods
    }

    /// A mod loaded after the one saved to (so it wins) that has this file.
    fn provided_above(&self, rel: &str) -> Option<String> {
        rgx_core::mods::active(&self.mods_dir)
            .into_iter()
            .filter(|m| m.dir.join(rel).is_file() && m.name.as_str() > self.mod_name.as_str())
            .map(|m| m.name)
            .last()
    }

    fn save_current(&mut self) {
        if let Some(id) = self.current_map.filter(|id| self.open.contains_key(id)) {
            if self.save_map(id) {
                self.mount(false);
            }
        }
    }

    /// Saves every map with unsaved changes. Returns false if any failed.
    fn save_all(&mut self) -> bool {
        let dirty = self.dirty_maps();
        let mut ok = true;
        for id in &dirty {
            ok &= self.save_map(*id);
        }
        if !dirty.is_empty() {
            self.mount(false);
        }
        // Maps kept only for their unsaved changes can go now.
        let keep = self.current_map;
        self.open.retain(|id, lm| Some(*id) == keep || lm.doc.dirty());
        ok
    }

    /// Deletes this mod's copy of a map (and its extra layers) and reloads
    /// what is underneath.
    fn revert_map(&mut self, id: u32) {
        for side in [mod_layers_path(&self.mods_dir, &self.mod_name, id), mod_lights_path(&self.mods_dir, &self.mod_name, id)] {
            match std::fs::remove_file(&side) {
                Ok(()) => self.log.push(format!("Deleted {}", side.display())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    self.log.push(format!("Could not delete {}: {e}", side.display()));
                    return;
                }
            }
        }
        let path = mod_map_path(&self.mods_dir, &self.mod_name, id);
        match std::fs::remove_file(&path) {
            Ok(()) => self.log.push(format!("Deleted {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.log.push(format!("{} does not exist; discarding unsaved changes only", path.display()))
            }
            Err(e) => {
                self.log.push(format!("Could not delete {}: {e}", path.display()));
                return;
            }
        }
        self.open.remove(&id);
        self.mount(false);
        self.failed_map = None;
        if self.current_map == Some(id) {
            self.selected_event = None;
            self.tools.light.sel.clear();
        }
    }

    // ---- editing commands

    fn undo(&mut self, redo: bool) {
        let Some(lm) = self.current_map.and_then(|id| self.open.get_mut(&id)) else { return };
        if lm.busy() {
            return;
        }
        let r = if redo { lm.doc.redo() } else { lm.doc.undo() };
        if r == Some(true) {
            lm.tiles_changed();
        }
        lightui::fix_selection(lm, &mut self.tools.light);
        if let Some(sel) = self.selected_event {
            if self.cur().is_some_and(|lm| lm.doc.event(sel).is_none()) {
                self.selected_event = None;
            }
        }
        if r.is_none() {
            self.log.push(format!("Nothing to {}", if redo { "redo" } else { "undo" }));
        }
    }

    fn delete_selected_event(&mut self) {
        let Some(id) = self.selected_event else { return };
        let Some(lm) = self.cur_mut() else { return };
        lm.doc.delete_event(id);
        self.selected_event = None;
        self.log.push(format!("Deleted event {id:03}"));
    }

    fn duplicate_selected_event(&mut self) {
        let Some(id) = self.selected_event else { return };
        let Some(lm) = self.cur_mut() else { return };
        let Some(ev) = lm.doc.event(id) else { return };
        // Next free tile to the right (or anywhere free on the row below).
        let (w, h) = (lm.doc.map.width as i32, lm.doc.map.height as i32);
        let taken = |x: i32, y: i32| lm.doc.map.events.iter().any(|e| e.x == x && e.y == y);
        let (sx, sy) = (ev.x, ev.y);
        let spot = (0..w * h)
            .map(|i| ((sx + 1 + i) % w.max(1), (sy + (sx + 1 + i) / w.max(1)) % h.max(1)))
            .find(|&(x, y)| !taken(x, y))
            .unwrap_or((sx, sy));
        if let Some(new) = lm.doc.duplicate_event(id, spot.0, spot.1) {
            self.selected_event = Some(new);
            self.log.push(format!("Duplicated event {id:03} as {new:03} at ({}, {})", spot.0, spot.1));
        }
    }

    // ---- play

    fn play(&mut self) {
        if self.running.is_some() {
            self.log.push("The game is already running".into());
            return;
        }
        let Some(dir) = self.game_dir.clone() else {
            self.log.push("No game folder to run".into());
            return;
        };
        self.music.stop_all();
        if !self.save_all() {
            self.log.push("Not starting the game: saving failed".into());
            return;
        }
        match play::Running::start(&dir) {
            Ok(r) => {
                self.log.push(format!("Started: {}", r.command));
                self.running = Some(r);
            }
            Err(e) => self.log.push(e),
        }
    }

    fn stop(&mut self) {
        if let Some(mut r) = self.running.take() {
            r.kill();
            for line in r.drain() {
                self.log.push(line);
            }
            self.log.push("Stopped the game".into());
        }
    }

    fn poll_game(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.running else { return };
        let lines = r.drain();
        let done = r.finished();
        self.log.extend(lines);
        if let Some(status) = done {
            // Collect output written just before exit.
            std::thread::sleep(std::time::Duration::from_millis(20));
            let rest = r.drain();
            self.log.extend(rest);
            self.log.push(format!("Game exited: {status}"));
            self.running = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    // ---- script

    /// Runs `--script` ops once the current map is open.
    fn run_script(&mut self) {
        if self.cur().is_none() || self.script.is_none() {
            return;
        }
        let ops = self.script.take().unwrap_or_default();
        for op in ops {
            self.log.push(format!("script: {op:?}"));
            self.run_op(op);
        }
    }

    fn run_op(&mut self, op: Op) {
        let layer = self.tools.layer;
        match op {
            Op::Save => return self.save_current(),
            Op::Play => return self.play(),
            Op::Revert => {
                self.confirm = self.current_map.map(Confirm::Revert);
                return;
            }
            Op::Undo => return self.undo(false),
            Op::Redo => return self.undo(true),
            Op::Layer(l) => {
                self.tools.layer = l;
                return;
            }
            Op::Select(event) => {
                self.selected_event = Some(event);
                return;
            }
            Op::Light(l) => {
                let Some(lm) = self.current_map.and_then(|id| self.open.get_mut(&id)) else { return };
                match lightui::run(lm, &mut self.tools.light, &mut self.view, &l) {
                    Ok(msg) => self.log.push(msg),
                    Err(e) => self.log.push(format!("script: {e}")),
                }
                return;
            }
            _ => {}
        }
        match op {
            Op::Tileset(t) => {
                self.tools.brush.tileset = t;
                self.palette.tileset = t;
                return;
            }
            Op::Target(t) => {
                self.tools.target = t;
                return;
            }
            _ => {}
        }
        let Some(id) = self.current_map else { return };
        let Some(lm) = self.open.get_mut(&id) else { return };
        let mut select = None;
        match op {
            Op::Move { event, to } => lm.doc.move_event(event, to.0, to.1),
            Op::Dup { event, to } => select = lm.doc.duplicate_event(event, to.0, to.1),
            Op::Delete(event) => lm.doc.delete_event(event),
            Op::Music(track, play) => music::set(&mut lm.doc, track, &play, None),
            Op::Graphic { event, page, graphic } => graphic::apply(&mut lm.doc, event, page, &graphic),
            Op::AddLayer(ts) => {
                let name = self.tilesets.iter().flatten().nth(ts).and_then(|t| t.as_ref()).map_or(String::new(), |t| t.name.clone());
                self.tools.target = Target::Extra(lm.doc.add_layer(ts, name));
                lm.tiles_changed();
            }
            Op::DelLayer(i) => {
                lm.doc.delete_layer(i);
                lm.tiles_changed();
            }
            Op::RenameLayer(i, name) => {
                lm.doc.rename_layer(i, name);
                lm.doc.seal();
            }
            Op::Pick(at) => {
                let (target, id, ts) = layers::pick(lm, layer, self.tools.target, at.0, at.1);
                self.tools.brush = tools::Brush::single_from(id, ts);
                self.tools.target = target;
                palette::highlight(&mut self.palette, id, ts);
                self.log.push(format!("Picked tile {id} (tileset {ts:?}) at ({}, {})", at.0, at.1));
            }
            paint => {
                // Painting ops act like the matching tool with a one-tile brush.
                let (tool, id) = match &paint {
                    Op::Stroke { id, .. } => (Tool::Pencil, *id),
                    Op::Rect { id, .. } => (Tool::Rect, *id),
                    Op::Fill { id, .. } => (Tool::Fill, *id),
                    Op::Erase(_) => (Tool::Eraser, 0),
                    Op::Shadow { .. } => (Tool::Shadow, 0),
                    Op::Region { .. } => (Tool::Region, 0),
                    _ => return,
                };
                let saved_tool = std::mem::replace(&mut self.tools.tool, tool);
                let brush = tools::Brush::single_from(id, self.tools.brush.tileset);
                let saved_brush = std::mem::replace(&mut self.tools.brush, brush.clone());
                let names = &self.tilesets;
                let (target, created) = layers::begin(&mut lm.doc, &mut self.tools, |ts| {
                    names.iter().flatten().nth(ts).and_then(|t| t.as_ref()).map_or_else(|| format!("Tileset {ts}"), |t| t.name.clone())
                });
                self.tools.tool = saved_tool;
                self.tools.brush = saved_brush;
                let mut stroke = Stroke::default();
                if let Some(table) = lm.doc.table_mut(target) {
                    let mut p = Painter::new(table, &mut stroke);
                    match paint {
                        Op::Stroke { points, .. } => {
                            let mut last = None;
                            for pt in points {
                                let path = match last {
                                    Some(a) => viewport::line(a, pt),
                                    None => vec![pt],
                                };
                                for c in path {
                                    p.stamp(&brush, layer, c.0, c.1);
                                }
                                last = Some(pt);
                            }
                        }
                        Op::Rect { a, b, .. } => p.rect(&brush, layer, a, b),
                        Op::Fill { at, .. } => p.flood(&brush, layer, at.0, at.1),
                        Op::Erase(at) => p.erase(layer, at.0, at.1),
                        Op::Shadow { at, quarter, on } => p.shadow(at.0, at.1, quarter, on),
                        Op::Region { at, region } => p.region(at.0, at.1, region),
                        _ => {}
                    }
                    p.finish();
                }
                if lm.doc.commit_stroke_on(target, &stroke, created) {
                    lm.tiles_changed();
                }
            }
        }
        if select.is_some() {
            self.selected_event = select;
        }
    }
}

/// The RPG Maker VX Ace RTP, under everything (`rgx_core::rtp`).
fn mount_rtp(vfs: &mut Vfs, home: &Path, log: &mut Vec<String>) {
    match rgx_core::rtp::find(home) {
        Some(dir) => {
            log.push(format!("Mounted RTP {}", dir.display()));
            vfs.mount(Box::new(DirSource::new("rtp", dir)));
        }
        None => log.push("No RPG Maker VX Ace RTP found".into()),
    }
}

fn mount_game(vfs: &mut Vfs, dir: &Path, log: &mut Vec<String>) {
    let archive = std::fs::read_dir(dir).ok().and_then(|rd| {
        rd.flatten().map(|e| e.path()).find(|p| {
            p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rgss3a"))
        })
    });
    if let Some(path) = archive {
        match Archive::open(&path) {
            Ok(a) => {
                log.push(format!("Mounted archive {} ({} files)", path.display(), a.entries().len()));
                vfs.mount(Box::new(ArchiveSource::new("archive", a)));
            }
            Err(e) => log.push(format!("Could not read {}: {e}", path.display())),
        }
    }
    if dir.is_dir() {
        vfs.mount(Box::new(DirSource::new("game", dir)));
        log.push(format!("Mounted game folder {}", dir.display()));
    } else {
        log.push(format!("Game folder not found: {}", dir.display()));
    }
}

/// The mods the game loads, plus the one edits are saved to even when it is
/// switched off (so what is edited is what is shown).
fn mount_mods(vfs: &mut Vfs, mods: &Path, own: &str, log: &mut Vec<String>) {
    for m in rgx_core::mods::list(mods) {
        if m.enabled {
            log.push(format!("Mounted mod {}", m.name));
        } else if m.name == own {
            log.push(format!("Mounted mod {} (switched off for the game; edits are saved to it)", m.name));
        } else {
            log.push(format!("Skipped mod {} (switched off)", m.name));
            continue;
        }
        vfs.mount(Box::new(DirSource::new(format!("mod:{}", m.name), m.dir)));
    }
}

impl TabViewer for State {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        match tab {
            Tab::Viewport => match self.cur() {
                Some(lm) => format!("Viewport: Map {:03}{}", lm.id, if lm.doc.dirty() { " *" } else { "" }).into(),
                None => "Viewport".into(),
            },
            t => t.name().into(),
        }
    }

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(("editor-tab", *tab))
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        match tab {
            Tab::Viewport => self.viewport(ui),
            Tab::Outliner => self.outliner(ui),
            Tab::Details => self.details(ui),
            Tab::Palette => {
                let choices = self.tileset_choices();
                let lm = self.current_map.and_then(|id| self.open.get_mut(&id));
                let (tr, on) = (&self.tr, self.show_tr);
                palette::show(ui, lm, &mut self.palette, &mut self.tools, &choices, &|n| shown_name(tr, on, n));
            }
            Tab::Content => self.content(ui),
            Tab::Log => self.output_log(ui),
            Tab::Commands => {
                let env = cmdui::Env { db: &self.cmd_db, tr: self.show_tr.then_some(&self.tr), assets: &self.assets };
                let doc = self.current_map.and_then(|id| self.open.get_mut(&id)).map(|lm| &mut lm.doc);
                cmdui::tab(ui, doc, self.selected_event, &mut self.cmd, &env);
            }
        }
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        match tab {
            Tab::Viewport | Tab::Palette | Tab::Commands => [false, false],
            // Rows fit the panel's width instead of running past it.
            Tab::Details => [false, true],
            _ => [true, true],
        }
    }
}

impl State {
    fn tool_bar(&mut self, ui: &mut egui::Ui) {
        // Row 1: the tools, then history and saving on the right.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            // Labels when they fit beside the undo/save buttons, else icons only.
            let font = egui::TextStyle::Button.resolve(ui.style());
            let pad = ui.spacing().button_padding.x * 2.0 + ui.spacing().item_spacing.x;
            let labelled: f32 = Tool::ALL
                .iter()
                .map(|&t| {
                    let text = format!("{} {}", keys::tool_icon(t), keys::short_label(t));
                    ui.fonts(|f| f.layout_no_wrap(text, font.clone(), egui::Color32::WHITE).size().x) + pad
                })
                .sum();
            let compact = labelled + 3.0 * 14.0 + 170.0 > ui.available_width();
            for t in Tool::ALL {
                let on = self.tools.tool == t;
                let tip = format!("{} ({})\n{}", t.label(), keys::key_text(keys::tool_key(t)), keys::tool_hint(t));
                let label = if compact { "" } else { keys::short_label(t) };
                if theme::tool_toggle(ui, on, keys::tool_icon(t), label).on_hover_text(tip).clicked() {
                    self.tools.tool = t;
                }
                // Tile painting tools | terrain data | lights.
                if matches!(t, Tool::Select | Tool::Eyedropper | Tool::Region) {
                    ui.add_space(3.0);
                    ui.separator();
                    ui.add_space(3.0);
                }
            }
            let (can_undo, can_redo, dirty) =
                self.cur().map_or((false, false, false), |lm| (lm.doc.can_undo(), lm.doc.can_redo(), lm.doc.dirty()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let save = egui::Button::new("💾 Save").min_size(egui::vec2(26.0, 24.0));
                if ui.add_enabled(dirty, save).on_hover_text("Save this map (Ctrl+S)").on_disabled_hover_text("No unsaved changes").clicked() {
                    self.save_current();
                }
                let redo = egui::Button::new("⟳").min_size(egui::vec2(26.0, 24.0));
                if ui.add_enabled(can_redo, redo).on_hover_text("Redo (Ctrl+Y / Ctrl+Shift+Z)").clicked() {
                    self.undo(true);
                }
                let undo = egui::Button::new("⟲").min_size(egui::vec2(26.0, 24.0));
                if ui.add_enabled(can_undo, undo).on_hover_text("Undo (Ctrl+Z)").clicked() {
                    self.undo(false);
                }
            });
        });
        // Row 2: the tool's options, then the view toggles.
        ui.horizontal_wrapped(|ui| {
            if self.tools.tool == Tool::Lights {
                theme::caption(ui, "LIGHTS");
                let lm = self.current_map.and_then(|id| self.open.get_mut(&id));
                let lines = lightui::tool_bar(ui, &mut self.tools.light, lm);
                self.log.extend(lines);
            } else {
                theme::caption(ui, "LAYER");
                ui.spacing_mut().item_spacing.x = 3.0;
                for l in LayerSel::ALL {
                    let tip = match l {
                        LayerSel::Auto => "Auto: A tiles go to layer 1, B-E tiles to layer 3 (A)".to_string(),
                        LayerSel::L3 => "Upper layer 3 (3)".to_string(),
                        l => format!("Lower layer {} ({})", l.label(), l.label()),
                    };
                    if theme::tool_toggle(ui, self.tools.layer == l, "", l.label()).on_hover_text(tip).clicked() {
                        self.tools.layer = l;
                    }
                }
                ui.spacing_mut().item_spacing.x = 8.0;
                if self.tools.tool == Tool::Region {
                    ui.separator();
                    theme::caption(ui, "REGION");
                    ui.add(egui::DragValue::new(&mut self.tools.region).range(0..=63)).on_hover_text("Region id to paint (0 clears)");
                }
            }
            ui.separator();
            if let Some(lm) = self.current_map.and_then(|id| self.open.get_mut(&id)) {
                viewport::view_bar(ui, lm, &mut self.view);
            }
        });
        ui.add_space(2.0);
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        if self.cur().is_some() {
            self.tool_bar(ui);
        }
        let current = self.current_map;
        let has_game = self.game_dir.is_some();
        match current.and_then(|id| self.open.get_mut(&id)) {
            Some(lm) => {
                let before = self.selected_event;
                let brush = self.tools.brush.clone();
                let lines = viewport::show(ui, lm, &mut self.view, &mut self.selected_event, &mut self.tools);
                self.log.extend(lines);
                if self.selected_event != before {
                    self.focus = Focus::Map;
                    lm.doc.seal();
                }
                if self.tools.brush != brush {
                    if let Some(&id) = self.tools.brush.ids.first() {
                        palette::highlight(&mut self.palette, id, self.tools.brush.tileset);
                    }
                }
            }
            None => {
                self.tools.hover = None;
                match (current, has_game) {
                    (Some(id), _) => theme::empty_state(
                        ui,
                        "⚠",
                        &format!("Map {id:03} could not be loaded"),
                        "The Output Log below says what went wrong.",
                    ),
                    (None, true) => theme::empty_state(
                        ui,
                        "🗺",
                        "No map open",
                        "Pick a map in the Outliner on the left to start editing.",
                    ),
                    (None, false) => theme::empty_state(
                        ui,
                        "🗁",
                        "No game open",
                        "Start the editor with a game folder: rgx-editor <game-dir>",
                    ),
                }
            }
        }
    }

    /// Every map id the Outliner knows: the tree's and the map files'.
    fn all_map_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.map_infos.iter().map(|m| m.id).chain(self.maps.iter().copied()).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The game progression order, starting the work on first use. The
    /// files are read here (a few MB) and decoded on another thread.
    fn progression(&mut self) -> Option<&[outline::Placed]> {
        if self.progression.is_none() {
            match self.progression_job.take() {
                Some(job) if job.is_finished() => match job.join() {
                    Ok(order) => {
                        let reached = order.iter().filter(|p| p.area.is_some()).count();
                        let areas = order.iter().filter_map(|p| p.area).max().map_or(0, |a| a + 1);
                        self.log.push(format!("Game progression: {reached} of {} maps reached, in {areas} areas", order.len()));
                        self.progression = Some(order);
                    }
                    Err(_) => {
                        self.log.push("Game progression: could not be worked out".into());
                        let unplaced = |id| outline::Placed { id, area: None, depth: 0 };
                        self.progression = Some(self.all_map_ids().into_iter().map(unplaced).collect());
                    }
                },
                Some(job) => self.progression_job = Some(job),
                None => {
                    let read = |vfs: &Vfs, path: &str| vfs.resolve(path, &[], Context::default()).and_then(|r| vfs.read(&r).ok());
                    let files: Vec<(u32, Vec<u8>)> =
                        self.maps.iter().filter_map(|&id| Some((id, read(&self.vfs, &format!("Data/Map{id:03}.rvdata2"))?))).collect();
                    let commons = read(&self.vfs, "Data/CommonEvents.rvdata2");
                    let (start, known) = (self.start.map(|s| s.0), self.all_map_ids());
                    self.progression_job = Some(std::thread::spawn(move || outline::compute(start, files, commons, known)));
                }
            }
        }
        self.progression.as_deref()
    }

    fn outliner(&mut self, ui: &mut egui::Ui) {
        use outline::MapSort;
        // Width of the progression position column.
        const STEP_W: f32 = 30.0;
        let (sort_before, search_before) = (self.map_sort, self.map_search.clone());
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("outliner-sort")
                .selected_text(self.map_sort.label())
                .show_ui(ui, |ui| {
                    for s in MapSort::ALL {
                        ui.selectable_value(&mut self.map_sort, s, s.label());
                    }
                })
                .response
                .on_hover_text(
                    "Game progression: grouped into areas, one per travel menu destination (in menu order) \
                     after the start, each in Transfer Player order from there",
                );
            let has_text = !self.map_search.is_empty();
            let room = if has_text { 26.0 + ui.spacing().item_spacing.x } else { 0.0 };
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.map_search)
                    .hint_text("Search id or name")
                    .desired_width(ui.available_width() - room),
            );
            if (edit.has_focus() || edit.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.map_search.clear();
            }
            if has_text && ui.small_button("✕").on_hover_text("Clear the search (Esc)").clicked() {
                self.map_search.clear();
            }
        });
        // Back to the current map when the list changes shape.
        if self.map_sort != sort_before || (!search_before.is_empty() && self.map_search.is_empty()) {
            self.reveal_map = 3;
        }
        // New results start at the top.
        let to_top = self.map_search != search_before && !self.map_search.is_empty();
        if self.maps.is_empty() && self.map_infos.is_empty() {
            ui.weak("None found.");
        }
        let query = self.map_search.trim().to_string();
        let searching = !query.is_empty();
        let mut clicked_map = None;
        let mut clicked_event = None;
        let dirty: HashSet<u32> = self.dirty_maps().into_iter().collect();
        let names: HashMap<u32, String> = self.map_infos.iter().map(|m| (m.id, m.name.clone())).collect();
        let parents: HashMap<u32, u32> = self.map_infos.iter().map(|m| (m.id, m.parent_id)).collect();
        // Rows: (map id, depth, has_children, matched the search, progression
        // position (from 1) and place).
        let mut rows: Vec<(u32, usize, bool, bool, Option<(usize, outline::Placed)>)> = Vec::new();
        // Each progression area's first map, for its heading.
        let mut area_first: HashMap<usize, u32> = HashMap::new();
        let hit = |id: u32| {
            let name = names.get(&id).map_or("", String::as_str);
            outline::matches(&query, id, name, &shown_name(&self.tr, self.show_tr, name))
        };
        let sort = if self.tree.is_empty() && self.map_sort == MapSort::Tree { MapSort::Id } else { self.map_sort };
        match sort {
            MapSort::Tree => {
                let matched: Vec<bool> = self.tree.iter().map(|r| hit(self.map_infos[r.index].id)).collect();
                let keep = outline::keep_with_ancestors(&self.tree, &matched);
                let mut hidden_below: Option<usize> = None;
                for (i, r) in self.tree.iter().enumerate() {
                    let id = self.map_infos[r.index].id;
                    if searching {
                        // Results show inside their folders, collapsed or not.
                        if keep[i] {
                            rows.push((id, r.depth, false, matched[i], None));
                        }
                        continue;
                    }
                    if hidden_below.is_some_and(|d| r.depth > d) {
                        continue;
                    }
                    hidden_below = None;
                    if r.has_children && self.collapsed.contains(&id) {
                        hidden_below = Some(r.depth);
                    }
                    rows.push((id, r.depth, r.has_children, true, None));
                }
                // Map files the tree does not mention.
                rows.extend(self.maps.iter().filter(|id| !names.contains_key(id) && hit(**id)).map(|&id| (id, 0, false, true, None)));
            }
            MapSort::Id | MapSort::Name => {
                let mut ids: Vec<u32> = self.all_map_ids().into_iter().filter(|&id| hit(id)).collect();
                if sort == MapSort::Name {
                    let key = |id: &u32| shown_name(&self.tr, self.show_tr, names.get(id).map_or("", String::as_str)).to_lowercase();
                    ids.sort_by_cached_key(|id| (key(id), *id));
                }
                rows.extend(ids.into_iter().map(|id| (id, 0, false, true, None)));
            }
            MapSort::Progression => {}
        }
        let mut working = false;
        if sort == MapSort::Progression {
            let order: Vec<outline::Placed> = self.progression().map(<[_]>::to_vec).unwrap_or_default();
            for p in &order {
                if let Some(a) = p.area {
                    area_first.entry(a).or_insert(p.id);
                }
            }
            working = self.progression.is_none();
            if working {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Following Transfer Player commands…");
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            let names = &names;
            let hit = |id: u32| {
                let name = names.get(&id).map_or("", String::as_str);
                outline::matches(&query, id, name, &shown_name(&self.tr, self.show_tr, name))
            };
            rows.extend(order.into_iter().enumerate().filter(|(_, p)| hit(p.id)).map(|(i, p)| (p.id, 0, false, true, Some((i + 1, p)))));
        }
        if !working && !rows.iter().any(|r| Some(r.0) == self.current_map) {
            // Not listed (filtered out or in a closed folder): nothing to scroll to.
            self.reveal_map = 0;
        }
        if searching && rows.is_empty() && !working {
            ui.weak("No map matches.");
        }
        // A map's folder, which says what a map called "２" is part of.
        let parent_name = |id: u32| parents.get(&id).and_then(|p| names.get(p)).map(|n| shown_name(&self.tr, self.show_tr, n));
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if to_top {
            area = area.vertical_scroll_offset(0.0);
        }
        area.show(ui, |ui| {
            let mut last_area = None;
            for (id, depth, has_children, matched, step) in rows {
                // A heading where a progression area begins.
                if let Some((_, p)) = step.filter(|(_, p)| last_area != Some(p.area)) {
                    last_area = Some(p.area);
                    let heading = match p.area {
                        Some(0) => "From the start map".to_string(),
                        Some(a) => {
                            let first = area_first.get(&a).copied().unwrap_or(p.id);
                            let name = names.get(&first).map_or(String::new(), |n| shown_name(&self.tr, self.show_tr, n));
                            match parent_name(first) {
                                Some(folder) => format!("Area {a} · {folder} › {name}"),
                                None => format!("Area {a} · {name}"),
                            }
                        }
                        None => "Not reached by any transfer".to_string(),
                    };
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(heading).weak().small()).on_hover_text(match p.area {
                        Some(0) => "Maps reached from the start map, not counting the travel menu",
                        Some(_) => "Maps reached from a travel menu destination",
                        None => "No direct Transfer Player leads to these maps",
                    });
                }
                let original = names.get(&id);
                let name = original.map(|n| shown_name(&self.tr, self.show_tr, n));
                let mut label = match &name {
                    Some(n) => format!("{id:03} {n}"),
                    None => format!("{id:03} (not in tree)"),
                };
                if dirty.contains(&id) {
                    label.push_str(" *");
                }
                ui.horizontal(|ui| {
                    ui.add_space(depth as f32 * 14.0);
                    if has_children {
                        let open = !self.collapsed.contains(&id);
                        if ui.small_button(if open { "⏷" } else { "⏵" }).clicked() && !self.collapsed.remove(&id) {
                            self.collapsed.insert(id);
                        }
                    } else if sort == MapSort::Tree {
                        ui.add_space(ui.spacing().interact_size.y);
                    }
                    if let Some((pos, p)) = step {
                        let hover = match (p.area, p.depth) {
                            (None, _) => "No direct Transfer Player leads here".to_string(),
                            (Some(0), 0) => "The start map".to_string(),
                            (Some(0), d) => format!("{d} transfer(s) from the start map"),
                            (Some(a), 0) => format!("First map of area {a}: a travel menu destination"),
                            (Some(a), d) => format!("{d} transfer(s) into area {a}"),
                        };
                        ui.add_sized([STEP_W, ui.spacing().interact_size.y], egui::Label::new(egui::RichText::new(format!("#{pos}")).weak().small()))
                            .on_hover_text(hover);
                    }
                    let on = self.current_map == Some(id) && self.selected_event.is_none();
                    // Folders shown only because a result is inside them stay dim.
                    let text: egui::WidgetText = match parent_name(id).filter(|_| sort != MapSort::Tree) {
                        // Flat lists name the folder, dimmed, after the map.
                        Some(folder) => {
                            let mut job = egui::text::LayoutJob::default();
                            let style = ui.style();
                            egui::RichText::new(label).append_to(&mut job, style, egui::FontSelection::Default, egui::Align::Center);
                            // Dim, but readable on the selection colour too.
                            let dim = match on {
                                true => style.visuals.selection.stroke.color.gamma_multiply(0.7),
                                false => style.visuals.weak_text_color(),
                            };
                            egui::RichText::new(format!("  {folder}")).color(dim).small().append_to(
                                &mut job,
                                style,
                                egui::FontSelection::Default,
                                egui::Align::Center,
                            );
                            job.into()
                        }
                        None if matched => egui::RichText::new(label).into(),
                        None => egui::RichText::new(label).weak().into(),
                    };
                    let mut row = ui.selectable_label(on, text);
                    // The original is what scripts see, so keep it one hover away.
                    if let (Some(o), Some(n)) = (original, &name) {
                        if o != n {
                            row = row.on_hover_text(o);
                        }
                    }
                    if row.clicked() {
                        clicked_map = Some(id);
                    }
                    if self.reveal_map > 0 && self.current_map == Some(id) {
                        row.scroll_to_me_animation(Some(egui::Align::Center), egui::style::ScrollAnimation::none());
                        self.reveal_map -= 1;
                    }
                });
                // Events of the selected map, under it.
                if self.current_map == Some(id) {
                    if let Some(lm) = self.open.get(&id) {
                        let indent = if sort == MapSort::Tree { ui.spacing().interact_size.y } else { 0.0 };
                        let indent = indent + if step.is_some() { STEP_W + ui.spacing().item_spacing.x } else { 0.0 };
                        for ev in &lm.doc.map.events {
                            ui.horizontal(|ui| {
                                ui.add_space(depth as f32 * 14.0 + indent + 18.0);
                                let on = self.selected_event == Some(ev.id);
                                let name = shown_name(&self.tr, self.show_tr, &ev.name);
                                let row = ui.selectable_label(on, format!("● {:03} {}", ev.id, name));
                                let row = if name != ev.name { row.on_hover_text(&ev.name) } else { row };
                                if row.clicked() {
                                    clicked_event = Some(ev.id);
                                }
                            });
                        }
                    }
                }
            }
        });
        if let Some(id) = clicked_map {
            self.select_map(id);
            self.selected_event = None;
        }
        if let Some(id) = clicked_event {
            self.selected_event = Some(id);
            self.focus = Focus::Map;
        }
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        match self.focus {
            Focus::File => self.file_details(ui),
            Focus::Map => self.map_details(ui),
        }
    }

    fn map_details(&mut self, ui: &mut egui::Ui) {
        let name = self.current_map.and_then(|id| self.map_infos.iter().find(|m| m.id == id)).map(|m| m.name.clone());
        let mod_path = self.current_map.map(|id| mod_map_path(&self.mods_dir, &self.mod_name, id));
        let (mods_dir, mod_name) = (&self.mods_dir, &self.mod_name);
        let sel = self.selected_event;
        let (tr, show_tr) = (&self.tr, self.show_tr);
        let env = cmdui::Env { db: &self.cmd_db, tr: show_tr.then_some(&self.tr), assets: &self.assets };
        let cmd = &mut self.cmd;
        let picker = &mut self.graphic;
        let lights_tool = self.tools.tool == Tool::Lights;
        let ls = &mut self.tools.light;
        let name_of = |n: &str| shown_name(tr, show_tr, n);
        let light_env = lightui::Env { cx: cmdtext::Ctx { db: &self.cmd_db, tr: show_tr.then_some(&self.tr) }, name_of: &name_of };
        let lights_to = self.current_map.map(|id| mod_lights_path(&self.mods_dir, &self.mod_name, id).display().to_string()).unwrap_or_default();
        let (assets, preview, log) = (&self.assets, &mut self.music, &mut self.log);
        let (files, vfs) = (&self.files, &self.vfs);
        // A track's file by base name, whatever its extension.
        let read_track = |t: music::Track, name: &str| -> Option<Vec<u8>> {
            let (_, base) = files.iter().find(|(p, _)| {
                let lower = p.to_lowercase();
                lower.rsplit_once('/').is_some_and(|(dir, file)| {
                    dir == t.folder() && file.rsplit_once('.').map_or(file, |(n, _)| n) == name.to_lowercase()
                })
            })?;
            vfs.read(base).ok()
        };
        let Some(lm) = self.current_map.and_then(|id| self.open.get_mut(&id)) else {
            ui.weak("Select a map in the Outliner or a file in the Content Browser.");
            return;
        };
        let mut revert = false;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if lights_tool {
                if lightui::light_details(ui, lm, ls, &light_env, picker) {
                    return;
                }
                ui.heading(format!("Map {:03} lighting{}", lm.id, if lm.doc.dirty() { " (unsaved)" } else { "" }));
                lightui::map_settings(ui, lm, ls, &light_env, picker, &lights_to);
                return;
            }
            if let Some(id) = sel.filter(|id| lm.doc.event(*id).is_some()) {
                let translation = tr.get(&lm.doc.event(id).map(|e| e.name.clone()).unwrap_or_default()).filter(|_| show_tr);
                event_details(ui, lm, id, translation, cmd, &env, picker);
                return;
            }
            let map = &lm.doc.map;
            ui.heading(format!("Map {:03}{}", lm.id, if lm.doc.dirty() { " (unsaved)" } else { "" }));
            let ts_name = lm.tileset.as_ref().map_or("(missing)".to_string(), |t| shown_name(tr, show_tr, &t.name));
            let name = name.unwrap_or_default();
            // Show both when they differ: the translation to read, the
            // original because scripts match on it.
            let name = match tr.get(&name).filter(|_| show_tr) {
                Some(t) => format!("{t}  ({name})"),
                None => name,
            };
            grid(
                ui,
                "map",
                &[
                    ("Name", name),
                    ("Display name", map.display_name.clone()),
                    ("Size", format!("{} x {}", map.width, map.height)),
                    ("Tileset", format!("{} {}", map.tileset_id, ts_name)),
                    ("Extra layers", if lm.doc.extra.is_empty() { "none".to_string() } else { lm.doc.extra.iter().map(|l| format!("{} (tileset {})", shown_name(tr, show_tr, &l.name), l.tileset_id)).collect::<Vec<_>>().join(", ") }),
                    ("Events", map.events.len().to_string()),
                ],
            );
            ui.add_space(4.0);
            egui::CollapsingHeader::new(egui::RichText::new("🎵 Audio on entry").strong())
                .id_salt("map-music-section")
                .default_open(true)
                .show(ui, |ui| {
                    music::section(ui, &mut lm.doc, assets, preview, &read_track, log);
                });
            if let Some(path) = &mod_path {
                ui.separator();
                ui.label(egui::RichText::new(format!("Saves to {}", path.display())).small().weak());
                // Revert also removes the mod's extra layers and lights.
                let exists = path.is_file()
                    || mod_layers_path(mods_dir, mod_name, lm.id).is_file()
                    || mod_lights_path(mods_dir, mod_name, lm.id).is_file();
                if ui
                    .add_enabled(exists || lm.doc.dirty(), egui::Button::new("Revert to original…"))
                    .on_hover_text("Delete the mod's copy of this map and reload the original")
                    .clicked()
                {
                    revert = true;
                }
            }
            if let Some(ts) = &lm.tileset {
                ui.separator();
                egui::CollapsingHeader::new("Tileset sheets").id_salt("map-sheets-section").show(ui, |ui| {
                    let rows: Vec<(&str, String)> = rpg::SHEET_LABELS
                        .iter()
                        .zip(&ts.sheet_names)
                        .map(|(l, n)| (*l, if n.is_empty() { "-".to_string() } else { n.clone() }))
                        .collect();
                    grid(ui, "sheets", &rows);
                });
            }
            egui::CollapsingHeader::new("Lighting").id_salt(("map-lighting-section", lm.id)).show(ui, |ui| {
                lightui::map_settings(ui, lm, ls, &light_env, picker, &lights_to);
            });
        });
        if revert {
            self.confirm = self.current_map.map(Confirm::Revert);
        }
    }

    fn file_details(&mut self, ui: &mut egui::Ui) {
        let Some(sel) = self.selected.filter(|&i| i < self.files.len()) else {
            ui.weak("Select a file in the Content Browser.");
            return;
        };
        let (path, base) = &self.files[sel];
        ui.heading(path.rsplit('/').next().unwrap_or(path));
        ui.label(format!("Path: {path}"));
        ui.label(format!("Provided by: {}", self.vfs.layer_name(base)));
        if let Some(id) = self.current_map {
            ui.separator();
            let ctx = Context { map_id: Some(id) };
            match self.vfs.resolve(path, &[], ctx) {
                Some(r) if &r != base => {
                    ui.label(format!("On map {id:03} this is replaced by:"));
                    ui.label(format!("{} ({})", r.path, self.vfs.layer_name(&r)));
                }
                _ => {
                    ui.label(format!("No override on map {id:03}."));
                }
            }
        }
        if !is_image(path) {
            return;
        }
        if self.preview.as_ref().is_none_or(|(i, _)| *i != sel) {
            let tex = match self.vfs.read(base) {
                Ok(bytes) => match viewport::decode_texture(ui.ctx(), path, &bytes) {
                    Ok(t) => Some(t),
                    Err(e) => {
                        self.log.push(format!("Preview of {path}: {e}"));
                        None
                    }
                },
                Err(e) => {
                    self.log.push(format!("Preview of {path}: {e}"));
                    None
                }
            };
            self.preview = Some((sel, tex));
        }
        ui.separator();
        match self.preview.as_ref().and_then(|(_, t)| t.as_ref()) {
            Some(tex) => {
                ui.label(format!("{} x {} px", tex.size[0], tex.size[1]));
                let size = egui::vec2(tex.size[0], tex.size[1]);
                let scale = (ui.available_width() / size.x).clamp(0.01, 4.0);
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.image((tex.handle.id(), size * scale));
                });
            }
            None => {
                ui.weak("No preview.");
            }
        }
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter files by path").desired_width(f32::INFINITY));
        });
        let needle = self.filter.to_lowercase();
        let shown: Vec<usize> = (0..self.files.len())
            .filter(|&i| needle.is_empty() || self.files[i].0.to_lowercase().contains(&needle))
            .collect();
        ui.weak(format!("{} of {} files", shown.len(), self.files.len()));
        let row = ui.text_style_height(&egui::TextStyle::Body);
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row, shown.len(), |ui, rows| {
            for &i in &shown[rows] {
                let on = self.selected == Some(i) && self.focus == Focus::File;
                if ui.selectable_label(on, &self.files[i].0).clicked() {
                    self.selected = Some(i);
                    self.focus = Focus::File;
                }
            }
        });
    }

    fn output_log(&mut self, ui: &mut egui::Ui) {
        let row = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show_rows(ui, row, self.log.len(), |ui, rows| {
            for line in &self.log[rows] {
                ui.monospace(line);
            }
        });
    }
}

fn grid(ui: &mut egui::Ui, id: &str, rows: &[(&str, String)]) {
    egui::Grid::new(id).num_columns(2).striped(true).show(ui, |ui| {
        for (k, v) in rows {
            ui.strong(*k);
            ui.label(v);
            ui.end_row();
        }
    });
}

/// Sets a page's instance variable inside an event object.
fn set_page_ivar(ev: &mut Value, page: usize, name: &str, v: Value) {
    if let Some(Value::Array(pages)) = ev.ivar_mut("@pages") {
        if let Some(p) = pages.get_mut(page) {
            p.set_ivar(name, v);
        }
    }
}

/// Editable details of one event; every change is an undoable edit.
fn event_details(
    ui: &mut egui::Ui,
    lm: &mut LoadedMap,
    id: u32,
    translation: Option<&str>,
    cmd: &mut cmdui::CmdUi,
    env: &cmdui::Env,
    picker: &mut Option<graphic::Picker>,
) {
    let Some(ev) = lm.doc.event(id).cloned() else { return };
    let (w, h) = (lm.doc.map.width as i32, lm.doc.map.height as i32);
    ui.heading(format!("Event {:03}", ev.id));
    egui::Grid::new("event").num_columns(2).striped(true).show(ui, |ui| {
        ui.strong("Name");
        let mut name = ev.name.clone();
        let r = ui.text_edit_singleline(&mut name);
        if r.changed() {
            lm.doc.modify_event(id, Some(format!("{id}:name")), |v| {
                v.set_ivar("@name", Value::Str(name.into_bytes()));
            });
        }
        if r.lost_focus() {
            lm.doc.seal();
        }
        ui.end_row();
        if let Some(t) = translation {
            ui.weak("Translation");
            ui.weak(t);
            ui.end_row();
        }
        ui.strong("Position");
        ui.horizontal(|ui| {
            let (mut x, mut y) = (ev.x, ev.y);
            let rx = ui.add(egui::DragValue::new(&mut x).range(0..=(w - 1).max(0)).prefix("x "));
            let ry = ui.add(egui::DragValue::new(&mut y).range(0..=(h - 1).max(0)).prefix("y "));
            if (rx.changed() || ry.changed()) && (x, y) != (ev.x, ev.y) {
                lm.doc.modify_event(id, Some(format!("{id}:pos")), |v| {
                    v.set_ivar("@x", Value::Int(x as i64));
                    v.set_ivar("@y", Value::Int(y as i64));
                });
            }
            // One drag or one typed value is one undo step.
            if rx.drag_stopped() || ry.drag_stopped() || rx.lost_focus() || ry.lost_focus() {
                lm.doc.seal();
            }
        });
        ui.end_row();
        ui.strong("Pages");
        ui.label(ev.pages.len().to_string());
        ui.end_row();
    });
    for (i, p) in ev.pages.iter().enumerate() {
        ui.separator();
        ui.strong(format!("Page {}", i + 1));
        let mut set = |name: &str, v: Value| {
            lm.doc.modify_event(id, Some(format!("{id}:{i}:{name}")), |e| set_page_ivar(e, i, name, v));
        };
        egui::Grid::new(("page", i)).num_columns(2).striped(true).show(ui, |ui| {
            ui.strong("Trigger");
            let mut t = p.trigger;
            egui::ComboBox::from_id_salt(("trigger", i)).selected_text(rpg::trigger_word(t)).show_ui(ui, |ui| {
                for k in 0..=4 {
                    ui.selectable_value(&mut t, k, rpg::trigger_word(k));
                }
            });
            if t != p.trigger {
                set("@trigger", Value::Int(t));
            }
            ui.end_row();
            ui.strong("Priority");
            let mut pr = p.priority_type;
            egui::ComboBox::from_id_salt(("priority", i)).selected_text(rpg::priority_word(pr)).show_ui(ui, |ui| {
                for k in 0..=2 {
                    ui.selectable_value(&mut pr, k, rpg::priority_word(k));
                }
            });
            if pr != p.priority_type {
                set("@priority_type", Value::Int(pr));
            }
            ui.end_row();
            ui.strong("Options");
            ui.vertical(|ui| {
                for (name, label, cur) in [
                    ("@walk_anime", "Walking", p.walk_anime),
                    ("@step_anime", "Stepping", p.step_anime),
                    ("@direction_fix", "Direction fix", p.direction_fix),
                    ("@through", "Through", p.through),
                ] {
                    let mut b = cur;
                    if ui.checkbox(&mut b, label).changed() {
                        set(name, Value::Bool(b));
                    }
                }
            });
            ui.end_row();
            ui.strong("Speed");
            let mut sp = p.move_speed;
            if ui.add(egui::DragValue::new(&mut sp).range(1..=6)).changed() && sp != p.move_speed {
                set("@move_speed", Value::Int(sp));
            }
            ui.end_row();
            ui.strong("Frequency");
            let mut fr = p.move_frequency;
            if ui.add(egui::DragValue::new(&mut fr).range(1..=5)).changed() && fr != p.move_frequency {
                set("@move_frequency", Value::Int(fr));
            }
            ui.end_row();
            ui.strong("Graphic");
            ui.vertical(|ui| {
                ui.label(graphic::describe(&p.graphic));
                if ui.button("Change…").on_hover_text("Pick a character sheet cell or a tile").clicked() {
                    *picker = Some(graphic::Picker::new(lm.id, id, i, &p.graphic));
                }
            });
            ui.end_row();
        });
        let count = cmdui::page_list(&lm.doc, id, i).map_or(0, <[Value]>::len);
        egui::CollapsingHeader::new(format!("Commands ({count})")).id_salt(("cmds", id, i)).default_open(count <= 30).show(ui, |ui| {
            if ui.button("Open in Event Commands").on_hover_text("Show this page full-size in the Event Commands tab").clicked() {
                cmd.show_page(lm.id, id, i);
            }
            cmdui::list(ui, egui::Id::new(("cmd-details-list", lm.id, id, i)), &mut lm.doc, id, i, cmd, env, false);
        });
    }
}

/// Fonts able to show the game's Japanese names: the game's own Gothic
/// fonts first, then a common system CJK font.
fn text_fonts(vfs: &Vfs, files: &[(String, Resolved)], log: &mut Vec<String>) -> Vec<(String, Vec<u8>, u32)> {
    let mut out = Vec::new();
    let mut game: Vec<&(String, Resolved)> = files
        .iter()
        .filter(|(p, _)| {
            let p = p.to_lowercase();
            p.starts_with("fonts/") && (p.ends_with(".ttf") || p.ends_with(".otf")) && p.contains("gothic")
        })
        .collect();
    // Proportional variants read better in the panels.
    game.sort_by_key(|(p, _)| !p.to_lowercase().contains("pgothic"));
    for (path, r) in game {
        match vfs.read(r) {
            Ok(bytes) => out.push((path.clone(), bytes, 0)),
            Err(e) => log.push(format!("Could not read font {path}: {e}")),
        }
    }
    for sys in ["/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"] {
        if !out.is_empty() {
            break;
        }
        if let Ok(bytes) = std::fs::read(sys) {
            out.push((sys.to_string(), bytes, 0));
            break;
        }
    }
    if out.is_empty() {
        log.push("No CJK font found; Japanese names show as boxes".into());
    }
    out
}

fn install_fonts(ctx: &egui::Context, fonts: Vec<(String, Vec<u8>, u32)>) {
    if fonts.is_empty() {
        return;
    }
    let mut defs = egui::FontDefinitions::default();
    for (name, bytes, index) in fonts {
        let mut data = egui::FontData::from_owned(bytes);
        data.index = index;
        defs.font_data.insert(name.clone(), data);
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            defs.families.entry(family).or_default().push(name.clone());
        }
    }
    ctx.set_fonts(defs);
}

/// Command line options.
/// What was wrong with a map's light file when it was loaded.
#[derive(Default)]
struct LightNotes {
    /// Settings that were skipped, each with the file's name.
    problems: Vec<String>,
    /// Why the whole file could not be used.
    error: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
struct Args {
    game_dir: Option<PathBuf>,
    map: Option<u32>,
    /// `--event <id>`: select that event of the `--map` map.
    event: Option<u32>,
    shot: Option<PathBuf>,
    /// `--view x,y,zoom`: centre on tile (x, y) at that zoom instead of fitting.
    view: Option<([f32; 2], f32)>,
    tool: Option<Tool>,
    /// `--theme dark|light`: the colour theme to start with.
    theme: Option<theme::Theme>,
    palette: Option<Sheet>,
    /// `--tileset <id>`: show that tileset in the palette.
    tileset: Option<usize>,
    /// `--mod <name>`: the mods/ subfolder saves go to.
    mod_name: Option<String>,
    script: Option<Vec<Op>>,
    /// `--input "<steps>"`: scripted pointer and keyboard input (see `inject.rs`).
    input: Option<Vec<inject::Step>>,
    /// `--render <file.png>` and its options: draw the `--map` map to a
    /// file and exit, without a window.
    render: preview::RenderArgs,
}

const USAGE: &str = "Usage: rgx-editor [game-dir] [--map <id>] [--event <id>] [--view x,y,zoom] [--shot <file.png>] \
                     [--tool <name>] [--theme dark|light] [--palette A|B|C|D|E] [--tileset <id>] [--mod <name>] [--script \"<ops>\"] [--input \"<steps>\"]\n\
                     \x20      rgx-editor [game-dir] --render <out.png> --map <id> [--area x,y,w,h] [--scale S] [--unlit] \
                     [--frame N] [--lights <file.toml>] [--marks] [--player x,y]";

fn parse_view(v: &str) -> Option<([f32; 2], f32)> {
    let parts: Vec<f32> = v.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() && z > 0.0 => Some(([x, y], z)),
        _ => None,
    }
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--map" => {
                let v = it.next().ok_or("--map needs a map id")?;
                out.map = Some(v.parse().map_err(|_| format!("bad map id {v:?}"))?);
            }
            "--event" => {
                let v = it.next().ok_or("--event needs an event id")?;
                out.event = Some(v.parse().map_err(|_| format!("bad event id {v:?}"))?);
            }
            "--view" => {
                let v = it.next().ok_or("--view needs x,y,zoom")?;
                out.view = Some(parse_view(&v).ok_or(format!("bad view {v:?}, expected x,y,zoom"))?);
            }
            "--shot" => out.shot = Some(it.next().ok_or("--shot needs a file name")?.into()),
            "--tool" => {
                let v = it.next().ok_or("--tool needs a tool name")?;
                let names: Vec<&str> = Tool::ALL.iter().map(|t| t.name()).collect();
                out.tool = Some(Tool::from_name(&v).ok_or(format!("unknown tool {v:?}; one of {}", names.join(", ")))?);
            }
            "--theme" => {
                let v = it.next().ok_or("--theme needs dark or light")?;
                out.theme = Some(theme::Theme::parse(&v).ok_or(format!("unknown theme {v:?}; dark or light"))?);
            }
            "--palette" => {
                let v = it.next().ok_or("--palette needs a sheet (A, B, C, D or E)")?;
                out.palette = Some(Sheet::parse(&v).ok_or(format!("bad palette sheet {v:?}"))?);
            }
            "--tileset" => {
                let v = it.next().ok_or("--tileset needs a tileset id")?;
                out.tileset = Some(v.parse().map_err(|_| format!("bad tileset id {v:?}"))?);
            }
            "--mod" => {
                let v = it.next().ok_or("--mod needs a folder name")?;
                if !valid_mod_name(&v) {
                    return Err(format!("bad mod name {v:?}: use a plain folder name"));
                }
                out.mod_name = Some(v);
            }
            "--input" => {
                let v = it.next().ok_or("--input needs steps")?;
                out.input = Some(inject::parse(&v)?);
            }
            "--script" => {
                let v = it.next().ok_or("--script needs ops")?;
                out.script = Some(script::parse(&v)?);
            }
            "--render" => out.render.out = Some(it.next().ok_or("--render needs a file name")?.into()),
            "--area" => {
                let v = it.next().ok_or("--area needs x,y,w,h")?;
                out.render.area = Some(preview::parse_area(&v).ok_or(format!("bad area {v:?}, expected x,y,w,h in tiles"))?);
            }
            "--scale" => {
                let v = it.next().ok_or("--scale needs a number")?;
                out.render.scale = Some(v.parse().ok().filter(|s: &f32| s.is_finite() && *s > 0.0).ok_or(format!("bad scale {v:?}"))?);
            }
            "--frame" => {
                let v = it.next().ok_or("--frame needs a number")?;
                out.render.frame = v.parse().map_err(|_| format!("bad frame {v:?}"))?;
            }
            "--lights" => out.render.lights = Some(it.next().ok_or("--lights needs a file name")?.into()),
            "--player" => {
                let v = it.next().ok_or("--player needs x,y")?;
                out.render.player = Some(preview::parse_point(&v).ok_or(format!("bad player position {v:?}, expected x,y"))?);
            }
            "--unlit" => out.render.unlit = true,
            "--marks" => out.render.marks = true,
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ if out.game_dir.is_none() => out.game_dir = Some(a.into()),
            _ => return Err(format!("unexpected argument {a:?}")),
        }
    }
    Ok(out)
}

/// The frame of the menu and status bars: the deepest background, so the
/// panels stand out between them.
fn bar_frame(ctx: &egui::Context) -> egui::Frame {
    let v = &ctx.style().visuals;
    egui::Frame::none().fill(theme::backdrop(v)).inner_margin(egui::Margin::symmetric(8.0, 3.0))
}

/// Screenshot-and-exit progress for `--shot`.
struct Shot {
    path: PathBuf,
    frames: u32,
    requested: bool,
}

struct Editor {
    dock: DockState<Tab>,
    state: State,
    shot: Option<Shot>,
    title: String,
    inject: Option<inject::Runner>,
    watch: Option<watch::Watch>,
    /// Colour theme, and the one last installed on the context.
    theme: theme::Theme,
    applied_theme: Option<theme::Theme>,
    show_keys: bool,
    show_about: bool,
}

/// The panel arrangement the editor opens with (and Window > Reset layout
/// goes back to): the viewport gets most of the window.
fn default_dock() -> DockState<Tab> {
    let mut dock = DockState::new(vec![Tab::Viewport, Tab::Commands]);
    let surface = dock.main_surface_mut();
    // Outliner over the tile palette on the left; Details gets the whole
    // right side, since an event's pages need the height.
    let [main, left] = surface.split_left(NodeIndex::root(), 0.2, vec![Tab::Outliner]);
    surface.split_below(left, 0.45, vec![Tab::Palette]);
    let [main, _] = surface.split_right(main, 0.7, vec![Tab::Details]);
    surface.split_below(main, 0.8, vec![Tab::Log, Tab::Content]);
    dock
}

impl Editor {
    fn new(state: State, shot: Option<PathBuf>) -> Self {
        Editor {
            dock: default_dock(),
            state,
            shot: shot.map(|path| Shot { path, frames: 0, requested: false }),
            title: String::new(),
            inject: None,
            watch: watch::Watch::start(std::path::Path::new("rgx-editor.log")),
            theme: theme::Theme::default(),
            applied_theme: None,
            show_keys: false,
            show_about: false,
        }
    }

    fn drive_shot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else { return };
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [w, h] = image.size;
            match image::save_buffer(&shot.path, image.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                Ok(()) => self.state.log.push(format!("Screenshot saved to {}", shot.path.display())),
                Err(e) => self.state.log.push(format!("Could not save screenshot {}: {e}", shot.path.display())),
            }
            for line in &self.state.log {
                println!("{line}");
            }
            self.shot = None;
            self.state.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        shot.frames += 1;
        // Wait until the map has been drawn a few times (textures uploaded)
        // and any script has run, or give up waiting after a while and
        // capture whatever is shown.
        let map_ready = match (self.state.current_map, self.state.cur()) {
            // A game started by the script gets a few seconds to print.
            (Some(_), Some(lm)) => {
                lm.frames_drawn >= 4 && self.state.script.is_none() && (self.state.running.is_none() || shot.frames >= 200)
            }
            (Some(_), None) => self.state.failed_map.is_some(),
            (None, _) => true,
        };
        if !shot.requested && ((map_ready && shot.frames >= 6) || shot.frames >= 600) {
            shot.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let typing = ctx.wants_keyboard_input();
        let (save_all, save, play, help, quit) = ctx.input_mut(|i| {
            // Ctrl+Shift+S first: Ctrl+S would match it too.
            let save_all = i.consume_shortcut(&sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::S));
            (
                save_all,
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::S)),
                i.consume_key(Modifiers::NONE, Key::F5),
                i.consume_key(Modifiers::NONE, Key::F1),
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::Q)),
            )
        });
        if save_all {
            self.state.save_all();
        } else if save {
            self.state.save_current();
        }
        if play {
            self.state.play();
        }
        if help {
            self.show_keys = !self.show_keys;
        }
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if typing {
            return;
        }
        if (self.show_keys || self.show_about) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.show_keys = false;
            self.show_about = false;
        }
        let cmd_keys = self.state.cmd.has_keyboard();
        if !cmd_keys {
            self.tool_keys(ctx);
        }
        if self.state.tools.tool == Tool::Lights && !cmd_keys {
            self.light_shortcuts(ctx);
        }
        let (redo, undo, redo_y, delete, dup) = ctx.input_mut(|i| {
            // Most specific first: Ctrl+Shift+Z before Ctrl+Z.
            let redo = i.consume_shortcut(&sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z));
            let undo = i.consume_shortcut(&sc(Modifiers::COMMAND, Key::Z));
            let redo_y = i.consume_shortcut(&sc(Modifiers::COMMAND, Key::Y));
            // Left for the command list when it has the keyboard.
            let delete = !cmd_keys && i.consume_key(Modifiers::NONE, Key::Delete);
            let dup = !cmd_keys && i.consume_shortcut(&sc(Modifiers::COMMAND, Key::D));
            (redo, undo, redo_y, delete, dup)
        });
        if undo {
            self.state.undo(false);
        }
        if redo || redo_y {
            self.state.undo(true);
        }
        if delete {
            self.state.delete_selected_event();
        }
        if dup {
            self.state.duplicate_selected_event();
        }
    }

    /// Single keys without modifiers: pick a tool or layer, fit the map.
    fn tool_keys(&mut self, ctx: &egui::Context) {
        use egui::Modifiers;
        let st = &mut self.state;
        let (tool, layer, fit) = ctx.input_mut(|i| {
            let tool = Tool::ALL.into_iter().find(|&t| i.consume_key(Modifiers::NONE, keys::tool_key(t)));
            // Layers only mean something to the tile tools.
            let layer = (st.tools.tool != Tool::Lights)
                .then(|| LayerSel::ALL.into_iter().find(|&l| i.consume_key(Modifiers::NONE, keys::layer_key(l))))
                .flatten();
            (tool, layer, i.consume_key(Modifiers::NONE, egui::Key::F))
        });
        if let Some(t) = tool {
            st.tools.tool = t;
        }
        if let Some(l) = layer {
            st.tools.layer = l;
        }
        if fit {
            if let Some(lm) = st.cur_mut() {
                lm.request_fit();
            }
        }
    }

    /// Delete, Ctrl+D, Ctrl+C, Ctrl+V and Esc for the selected lights and
    /// windows, Ctrl+A to select all of them.
    fn light_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let st = &mut self.state;
        let Some(lm) = st.current_map.and_then(|id| st.open.get_mut(&id)) else { return };
        if lm.busy() {
            return;
        }
        let ls = &mut st.tools.light;
        let has = !ls.sel.is_empty();
        let (del, dup, copy, paste, esc, all) = ctx.input_mut(|i| {
            let copy_ev = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let paste_ev = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
            i.events.retain(|e| !matches!(e, egui::Event::Copy | egui::Event::Paste(_)));
            (
                has && i.consume_key(Modifiers::NONE, Key::Delete),
                has && i.consume_key(Modifiers::COMMAND, Key::D),
                copy_ev || i.consume_key(Modifiers::COMMAND, Key::C),
                paste_ev || i.consume_key(Modifiers::COMMAND, Key::V),
                has && i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::COMMAND, Key::A),
            )
        });
        let msg = if del {
            lightui::delete(lm, ls)
        } else if dup {
            lightui::duplicate(lm, ls)
        } else if copy {
            lightui::copy(lm, ls)
        } else if paste {
            lightui::paste(lm, ls)
        } else if all {
            Some(lightui::select_all(lm, ls))
        } else {
            None
        };
        if esc {
            ls.sel.clear();
        }
        st.log.extend(msg);
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        let st = &mut self.state;
        // A menu entry with its shortcut on the right.
        let item = |text: &str, keys: &str| egui::Button::new(text).shortcut_text(keys);
        egui::TopBottomPanel::top("menu").frame(bar_frame(ctx)).show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    ui.set_min_width(230.0);
                    let dirty = st.cur().is_some_and(|lm| lm.doc.dirty());
                    if ui.add_enabled(dirty, item("💾 Save map", "Ctrl+S")).clicked() {
                        st.save_current();
                        ui.close_menu();
                    }
                    if ui.add_enabled(!st.dirty_maps().is_empty(), item("Save all", "Ctrl+Shift+S")).clicked() {
                        st.save_all();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(st.current_map.is_some(), item("⟲ Revert map to original…", ""))
                        .on_hover_text("Drop this mod's copy of the map and reload it from the game (asks first)")
                        .clicked()
                    {
                        st.confirm = st.current_map.map(Confirm::Revert);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.add(item("Quit", "Ctrl+Q")).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close_menu();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    ui.set_min_width(230.0);
                    let (can_undo, can_redo) = st.cur().map_or((false, false), |lm| (lm.doc.can_undo(), lm.doc.can_redo()));
                    if ui.add_enabled(can_undo, item("⟲ Undo", "Ctrl+Z")).clicked() {
                        st.undo(false);
                        ui.close_menu();
                    }
                    if ui.add_enabled(can_redo, item("⟳ Redo", "Ctrl+Y")).clicked() {
                        st.undo(true);
                        ui.close_menu();
                    }
                    ui.separator();
                    let has_event = st.selected_event.is_some();
                    if ui.add_enabled(has_event, item("Duplicate event", "Ctrl+D")).clicked() {
                        st.duplicate_selected_event();
                        ui.close_menu();
                    }
                    if ui.add_enabled(has_event, item("🗑 Delete event", "Del")).clicked() {
                        st.delete_selected_event();
                        ui.close_menu();
                    }
                });
                ui.menu_button("Tools", |ui| {
                    ui.set_min_width(200.0);
                    for t in Tool::ALL {
                        let on = st.tools.tool == t;
                        let text = format!("{}  {}", keys::tool_icon(t), t.label());
                        let mut text = egui::RichText::new(text);
                        if on {
                            text = text.strong().color(ui.visuals().hyperlink_color);
                        }
                        let b = egui::Button::new(text).shortcut_text(keys::key_text(keys::tool_key(t)));
                        if ui.add(b).on_hover_text(keys::tool_hint(t)).clicked() {
                            st.tools.tool = t;
                            ui.close_menu();
                        }
                        if matches!(t, Tool::Select | Tool::Eyedropper | Tool::Region) {
                            ui.separator();
                        }
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.set_min_width(260.0);
                    let has_map = st.cur().is_some();
                    if ui.add_enabled(has_map, item("⛶ Fit map", "F")).clicked() {
                        if let Some(lm) = st.cur_mut() {
                            lm.request_fit();
                        }
                        ui.close_menu();
                    }
                    ui.checkbox(&mut st.view.grid, "Tile grid");
                    ui.checkbox(&mut st.view.markers, "Event markers");
                    let mut on = st.cur().map_or(st.view.lighting.unwrap_or(false), |lm| lightui::preview_on(lm, &st.view));
                    if ui.checkbox(&mut on, "Lighting preview").on_hover_text("Shows the map as the game lights it").changed() {
                        st.view.lighting = Some(on);
                    }
                    let label = format!("Translated names ({} entries)", st.tr.len());
                    ui.checkbox(&mut st.show_tr, label);
                    ui.separator();
                    ui.label(egui::RichText::new("Theme").small().weak());
                    for t in theme::Theme::ALL {
                        if ui.radio(self.theme == t, format!("{} {}", t.icon(), t.label())).clicked() {
                            self.theme = t;
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button("Window", |ui| {
                    ui.set_min_width(210.0);
                    for tab in Tab::ALL {
                        let at = self.dock.find_tab(&tab);
                        let mark = if at.is_some() { "✔" } else { "  " };
                        let tip = if at.is_some() { "Bring this panel to the front" } else { "Open this panel" };
                        if ui.button(format!("{mark}  {}", tab.name())).on_hover_text(tip).clicked() {
                            match at {
                                Some(at) => {
                                    self.dock.set_active_tab(at);
                                    self.dock.set_focused_node_and_surface((at.0, at.1));
                                }
                                None => self.dock.push_to_focused_leaf(tab),
                            }
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("Reset layout").on_hover_text("Put every panel back where it starts").clicked() {
                        self.dock = default_dock();
                        ui.close_menu();
                    }
                });
                ui.menu_button("Help", |ui| {
                    ui.set_min_width(230.0);
                    if ui.add(item("⌨ Keyboard shortcuts", "F1")).clicked() {
                        self.show_keys = true;
                        ui.close_menu();
                    }
                    if ui.button("ℹ About").clicked() {
                        self.show_about = true;
                        ui.close_menu();
                    }
                });
                ui.add_space(8.0);
                if st.running.is_some() {
                    let stop = egui::Button::new(egui::RichText::new("⏹ Stop").color(ui.visuals().strong_text_color()))
                        .fill(ui.visuals().error_fg_color.gamma_multiply(0.6));
                    if ui.add(stop).on_hover_text("Stop the running game").clicked() {
                        st.stop();
                    }
                    ui.weak("game running…");
                } else {
                    let play = egui::Button::new(egui::RichText::new("▶ Play").color(ui.visuals().selection.stroke.color))
                        .fill(ui.visuals().selection.bg_fill);
                    if ui
                        .add_enabled(st.game_dir.is_some(), play)
                        .on_hover_text("Save all maps and run the game (F5)")
                        .on_disabled_hover_text("No game folder open")
                        .clicked()
                    {
                        st.play();
                    }
                }
            });
        });
    }

    /// The bar along the bottom: map, cursor, tool, layer, a hint for the
    /// tool, and whether anything is unsaved.
    fn status_bar(&mut self, ctx: &egui::Context) {
        let st = &self.state;
        egui::TopBottomPanel::bottom("status").frame(bar_frame(ctx)).exact_height(26.0).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let weak = ui.visuals().weak_text_color();
                let sep = |ui: &mut egui::Ui| {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("│").color(ui.visuals().widgets.noninteractive.bg_stroke.color));
                    ui.add_space(4.0);
                };
                // Right side first, so the hint on the left is the part cut short.
                let dirty = st.dirty_maps();
                let rest = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if dirty.is_empty() {
                        ui.label(egui::RichText::new("✔ All saved").color(weak));
                    } else {
                        let list: Vec<String> = dirty.iter().map(|id| format!("{id:03}")).collect();
                        let n = dirty.len();
                        ui.label(
                            egui::RichText::new(format!("● {n} unsaved map{}", if n == 1 { "" } else { "s" }))
                                .color(ui.visuals().warn_fg_color),
                        )
                        .on_hover_text(format!("Unsaved: {}\nCtrl+S saves this map, Ctrl+Shift+S all of them", list.join(", ")));
                    }
                    sep(ui);
                    let to = st.mods_dir.join(&st.mod_name);
                    let game = st.game_dir.as_ref().map_or("no game open".into(), |d| d.display().to_string());
                    ui.label(egui::RichText::new(format!("🗁 {}", to.display())).color(weak))
                        .on_hover_text(format!("Game: {game}\nSaving to: {}", to.display()));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        match st.cur() {
                            Some(lm) => {
                                let name = st.map_infos.iter().find(|m| m.id == lm.id).map(|m| shown_name(&st.tr, st.show_tr, &m.name));
                                let title = match name {
                                    Some(n) if !n.is_empty() => format!("🗺 Map {:03} · {n}", lm.id),
                                    _ => format!("🗺 Map {:03}", lm.id),
                                };
                                ui.add(egui::Label::new(egui::RichText::new(title).strong()).truncate().wrap_mode(egui::TextWrapMode::Truncate));
                                sep(ui);
                                let at = st.tools.hover.map_or("–, –".to_string(), |(x, y)| format!("{x}, {y}"));
                                ui.label(egui::RichText::new(format!("⌖ {at}")).monospace()).on_hover_text("Tile under the cursor");
                                ui.label(
                                    egui::RichText::new(format!("{}×{} · {:.0}%", lm.doc.map.width, lm.doc.map.height, lm.camera.zoom * 100.0))
                                        .color(weak),
                                )
                                .on_hover_text("Map size in tiles and zoom");
                                sep(ui);
                                let t = st.tools.tool;
                                ui.label(format!("{} {}", keys::tool_icon(t), t.label()));
                                if t != Tool::Lights {
                                    ui.label(egui::RichText::new(format!("Layer {}", st.tools.layer.label())).color(weak));
                                }
                                if t == Tool::Region {
                                    ui.label(egui::RichText::new(format!("Region {}", st.tools.region)).color(weak));
                                }
                                sep(ui);
                                let hint = format!("{} · {}", keys::tool_hint(t), keys::NAV_HINT);
                                ui.add(egui::Label::new(egui::RichText::new(hint).color(weak)).truncate());
                            }
                            None => {
                                ui.label(egui::RichText::new("No map open · pick one in the Outliner · F1 lists the shortcuts").color(weak));
                            }
                        }
                    });
                });
                let _ = rest;
            });
        });
    }

    /// Command dialogs, the Insert picker, and requests from the lists.
    fn command_windows(&mut self, ctx: &egui::Context) {
        let st = &mut self.state;
        let env = cmdui::Env { db: &st.cmd_db, tr: st.show_tr.then_some(&st.tr), assets: &st.assets };
        let doc = st.cmd.window_map().and_then(|id| st.open.get_mut(&id)).map(|lm| &mut lm.doc);
        cmdui::windows(ctx, &mut st.cmd, doc, &env);
        st.cmd.end_frame();
        st.log.append(&mut st.cmd.log);
        if std::mem::take(&mut st.cmd.open_tab) {
            match self.dock.find_tab(&Tab::Commands) {
                Some(at) => {
                    self.dock.set_active_tab(at);
                    self.dock.set_focused_node_and_surface((at.0, at.1));
                }
                None => self.dock.push_to_focused_leaf(Tab::Commands),
            }
        }
    }

    fn graphic_window(&mut self, ctx: &egui::Context) {
        let st = &mut self.state;
        let Some(p) = &mut st.graphic else { return };
        let Some(lm) = st.open.get_mut(&p.map) else {
            st.graphic = None;
            return;
        };
        if !graphic::window(ctx, p, lm, &st.vfs, &st.char_names, &mut st.log) {
            st.graphic = None;
        }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(c) = self.state.confirm else { return };
        let mut open = true;
        let mut answer = None;
        let title = match c {
            Confirm::Revert(_) => "⟲ Revert map?",
            Confirm::Quit => "⚠ Unsaved changes",
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                match c {
                    Confirm::Revert(id) => {
                        let path = mod_map_path(&self.state.mods_dir, &self.state.mod_name, id);
                        let side = mod_layers_path(&self.state.mods_dir, &self.state.mod_name, id);
                        let lights = mod_lights_path(&self.state.mods_dir, &self.state.mod_name, id);
                        let files: Vec<String> =
                            [path, side, lights].iter().filter(|p| p.is_file()).map(|p| p.display().to_string()).collect();
                        let what = if files.is_empty() { "Discard the changes to".to_string() } else { format!("Delete {} and reload", files.join(" and ")) };
                        ui.label(format!(
                            "{what} map {id:03} from the layers below it?\nUnsaved changes to this map are lost."
                        ));
                    }
                    Confirm::Quit => {
                        let list: Vec<String> = self.state.dirty_maps().iter().map(|id| format!("{id:03}")).collect();
                        ui.label(format!("These maps have unsaved changes: {}", list.join(", ")));
                        ui.weak("Quitting without saving loses them.");
                    }
                }
                ui.add_space(8.0);
                let v = ui.visuals().clone();
                let primary = |text: &str| {
                    egui::Button::new(egui::RichText::new(text).color(v.selection.stroke.color)).fill(v.selection.bg_fill)
                };
                let danger = |text: &str| egui::Button::new(egui::RichText::new(text).color(v.error_fg_color));
                ui.horizontal(|ui| match c {
                    Confirm::Revert(_) => {
                        if ui.add(danger("Revert")).clicked() {
                            answer = Some(1);
                        }
                        if ui.button("Cancel").clicked() {
                            answer = Some(0);
                        }
                    }
                    Confirm::Quit => {
                        if ui.add(primary("💾 Save all and quit")).clicked() {
                            answer = Some(2);
                        }
                        if ui.add(danger("Quit without saving")).clicked() {
                            answer = Some(1);
                        }
                        if ui.button("Cancel").clicked() {
                            answer = Some(0);
                        }
                    }
                });
            });
        if !open {
            answer = Some(0);
        }
        let Some(a) = answer else { return };
        self.state.confirm = None;
        match (c, a) {
            (Confirm::Revert(id), 1) => self.state.revert_map(id),
            (Confirm::Quit, 2) => {
                if self.state.save_all() {
                    self.state.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            (Confirm::Quit, 1) => {
                self.state.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

impl eframe::App for Editor {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let Some(runner) = &mut self.inject else { return };
        if runner.feed(ctx, raw_input) {
            for line in self.state.log.iter().chain(&runner.log) {
                println!("{line}");
            }
            self.inject = None;
            self.state.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(w) = &self.watch {
            w.note("editor exiting normally");
        }
        if self.state.running.is_some() {
            self.state.stop();
            println!("Stopped the game on exit");
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(w) = &self.watch {
            w.begin_frame();
            if ctx.input(|i| i.viewport().close_requested()) {
                w.note("close requested by the window system");
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.state.allow_close && !self.state.dirty_maps().is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.state.confirm = Some(Confirm::Quit);
        }
        self.state.sync_loaded_map(ctx);
        self.state.prepare(ctx);
        self.state.run_script();
        self.state.poll_game(ctx);
        if self.applied_theme != Some(self.theme) {
            theme::apply(ctx, self.theme);
            self.applied_theme = Some(self.theme);
        }
        self.shortcuts(ctx);
        self.menu_bar(ctx);
        self.status_bar(ctx);
        self.state.cmd.begin_frame(ctx);
        // The panels sit on the deepest background, which also shows in the
        // gaps between them and around their rounded corners.
        let backdrop = egui::Frame::none().fill(theme::backdrop(&ctx.style().visuals));
        egui::CentralPanel::default().frame(backdrop).show(ctx, |ui| {
            DockArea::new(&mut self.dock)
                .style(theme::dock_style(ui.style().as_ref()))
                .show_inside(ui, &mut self.state);
        });
        self.command_windows(ctx);
        self.graphic_window(ctx);
        self.confirm_window(ctx);
        keys::window(ctx, &mut self.show_keys);
        keys::about(ctx, &mut self.show_about);
        let dirty = !self.state.dirty_maps().is_empty();
        let title = format!("{}rgx editor", if dirty { "* " } else { "" });
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.drive_shot(ctx);
        if let Some(w) = &mut self.watch {
            w.end_frame(&self.state.log);
        }
    }
}

/// No game found: asks for its folder once and remembers it in `rgx.toml`.
fn pick_game(home: &std::path::Path) -> Option<PathBuf> {
    let picked = rfd::FileDialog::new()
        .set_title("Choose your Black Souls folder (the one with Game.exe)")
        .set_directory(home)
        .pick_folder()?;
    if rgx_core::home::is_game(&picked) {
        let _ = rgx_core::home::remember_game(home, &picked);
    }
    Some(picked)
}

fn main() -> eframe::Result {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    // A given game folder is read against where the editor was started;
    // mods and settings are then found from the editor's home folder.
    let cwd = std::env::current_dir().unwrap_or_default();
    let home = rgx_core::home::dir();
    let game_dir = match args.game_dir {
        Some(dir) => Some(cwd.join(dir)),
        None if args.render.out.is_some() => None,
        None => rgx_core::home::find_game(&home).or_else(|| pick_game(&home)),
    };
    if home != cwd && args.render.out.is_none() && args.shot.is_none() {
        let _ = std::env::set_current_dir(&home);
    }
    let mut state = State::open(game_dir, args.mod_name.unwrap_or_else(|| DEFAULT_MOD.into()));
    if args.render.out.is_some() {
        let done = match args.map {
            Some(id) => state.render(id, &args.render),
            None => Err("--render needs --map <id>".into()),
        };
        match done {
            Ok(line) => println!("{line}"),
            Err(e) => {
                eprintln!("render failed: {e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    if let Some(id) = args.map {
        state.select_map(id);
        state.reveal_map = 3;
    }
    state.initial_view = args.view;
    state.selected_event = args.event;
    if let Some(t) = args.tool {
        state.tools.tool = t;
    }
    if let Some(p) = args.palette {
        state.palette.sheet = p;
    }
    state.palette.tileset = args.tileset;
    state.script = args.script;
    let fonts = text_fonts(&state.vfs, &state.files, &mut state.log);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 860.0]).with_app_id("rgx-editor"),
        ..Default::default()
    };
    let shot = args.shot;
    let input = args.input;
    let start_theme = args.theme.unwrap_or_default();
    // Scripted input uses window coordinates, so the window must not be
    // resized or scaled by the desktop: a fixed size makes it float.
    let options = match &input {
        Some(_) => eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_app_id("rgx-editor")
                .with_inner_size([1500.0, 900.0])
                .with_min_inner_size([1500.0, 900.0])
                .with_max_inner_size([1500.0, 900.0])
                .with_resizable(false),
            ..Default::default()
        },
        None => options,
    };
    eframe::run_native(
        "rgx editor",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx, fonts);
            let mut editor = Editor::new(state, shot);
            editor.theme = start_theme;
            if let Some(steps) = input {
                cc.egui_ctx.set_pixels_per_point(1.0);
                editor.inject = Some(inject::Runner::new(steps));
            }
            Ok(Box::new(editor))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_options_parse() {
        let got = parse_args("game --render out.png --map 49 --area 10,20,30,40 --scale 0.5 --unlit --frame 7 --lights draft.toml --marks --player 3,4.5".split(' ').map(String::from)).unwrap();
        assert_eq!(got.map, Some(49));
        assert_eq!(
            got.render,
            preview::RenderArgs {
                out: Some("out.png".into()),
                area: Some([10, 20, 30, 40]),
                scale: Some(0.5),
                unlit: true,
                frame: 7,
                lights: Some("draft.toml".into()),
                marks: true,
                player: Some([3.0, 4.5]),
            }
        );
        for bad in ["--render", "--area 1,2,3", "--scale 0", "--scale big", "--frame -1", "--player 1"] {
            assert!(parse_args(bad.split(' ').map(String::from)).is_err(), "{bad}");
        }
        assert_eq!(parse_args(["game".to_string()]).unwrap().render, preview::RenderArgs::default());
    }

    /// Prints the progression order of the game in `../../game` (or
    /// `$RGX_GAME`): `cargo test -p rgx-editor -- --ignored --nocapture progression_of_the_game`.
    #[test]
    #[ignore = "needs the game's data"]
    fn progression_of_the_game() {
        let dir = std::env::var_os("RGX_GAME").map_or_else(|| PathBuf::from("../../game"), PathBuf::from);
        let mut state = State::open(Some(dir), DEFAULT_MOD.into());
        // Mods (and their translations) as the editor sees them from the workspace root.
        state.mods_dir = std::env::var_os("RGX_MODS").map_or_else(|| PathBuf::from("../../mods"), PathBuf::from);
        state.mount(false);
        state.tr = translate::Table::load(&state.vfs, &state.files);
        let order = loop {
            if let Some(o) = state.progression() {
                break o.to_vec();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let names: HashMap<u32, String> = state.map_infos.iter().map(|m| (m.id, m.name.clone())).collect();
        for (i, p) in order.iter().enumerate() {
            let name = names.get(&p.id).map_or("", String::as_str);
            println!("#{}\t{:?}.{}\t{:03}\t{name}\t{}", i + 1, p.area, p.depth, p.id, shown_name(&state.tr, true, name));
        }
        assert!(order.first().is_some_and(|p| p.area == Some(0) && p.depth == 0));
    }

    #[test]
    fn map_ids_come_from_data_file_names() {
        assert_eq!(map_id("Data/Map012.rvdata2"), Some(12));
        assert_eq!(map_id("data/MapInfos.rvdata2"), None);
        assert_eq!(map_id("Graphics/Map012.png"), None);
    }

    #[test]
    fn command_line() {
        let a = |s: &str| parse_args(s.split_whitespace().map(String::from));
        assert_eq!(a("").unwrap(), Args::default());
        let got = a("game --map 12 --shot out.png").unwrap();
        assert_eq!(got.game_dir, Some("game".into()));
        assert_eq!(got.map, Some(12));
        assert_eq!(got.shot, Some("out.png".into()));
        assert!(a("--map x").is_err());
        assert!(a("--map").is_err());
        assert!(a("--bogus").is_err());
        assert!(a("a b").is_err());
        assert_eq!(a("--map 1 --event 7").unwrap().event, Some(7));
        assert_eq!(a("--view 3,4.5,2").unwrap().view, Some(([3.0, 4.5], 2.0)));
        assert!(a("--view 3,4").is_err());
        assert!(a("--view 1,1,0").is_err());
        assert_eq!(a("--tool rect").unwrap().tool, Some(Tool::Rect));
        assert!(a("--tool brush").is_err());
        assert_eq!(a("--theme light").unwrap().theme, Some(theme::Theme::Light));
        assert!(a("--theme blue").is_err());
        assert_eq!(a("--palette b").unwrap().palette, Some(Sheet::B));
        assert_eq!(a("--tileset 4").unwrap().tileset, Some(4));
        assert!(a("--tileset x").is_err());
        assert!(a("--palette Z").is_err());
        assert_eq!(a("--mod editor_test").unwrap().mod_name.as_deref(), Some("editor_test"));
        assert!(a("--mod ../game").is_err());
        assert!(a("--mod ..").is_err());
        let s = parse_args(["--script".to_string(), "paint 1,2 2816; save".to_string()]).unwrap();
        assert_eq!(s.script.map(|v| v.len()), Some(2));
        assert!(parse_args(["--script".to_string(), "paint".to_string()]).is_err());
    }

    #[test]
    fn mod_paths_stay_under_mods() {
        let p = mod_map_path(Path::new("mods"), "editor", 7);
        assert_eq!(p, PathBuf::from("mods/editor/Data/Map007.rvdata2"));
        assert_eq!(mod_layers_path(Path::new("mods"), "editor", 7), PathBuf::from("mods/editor/Data/Map007.layers"));
        assert_eq!(layers_path(12), "Data/Map012.layers");
        assert!(valid_mod_name("editor_test"));
        assert!(!valid_mod_name("a/b"));
        assert!(!valid_mod_name(""));
    }
}
