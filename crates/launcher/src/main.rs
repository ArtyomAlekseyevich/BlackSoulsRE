// A release build on Windows opens no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! The launcher: one small window that starts either the game (rgx-player)
//! or the editor (rgx-editor), whichever the player picks.
//!
//! Usage: rgx-launcher [--start game|editor] [--update] [--shot <file.png>]
//!
//! `--start` skips the window and starts that program straight away (for
//! shortcuts).
//!
//! Both programs are looked for beside the launcher (then on the PATH) and
//! started in the same home folder (`rgx_core::home::dir`), so they find the
//! same `rgx.toml`, `mods/`, `saves/` and game. The launcher shows which game
//! it found and can choose and remember another; the programs themselves
//! still ask when none is found.
//!
//! `--update` installs a newer release, if there is one, and exits.
//!
//! Keys: Left / Right (or Tab) pick, Enter starts, P plays, E edits,
//! M opens the Mods panel, U installs an update on offer, Escape quits.
//!
//! The Mods panel lists the folders in `mods/` with a switch for each
//! (Up / Down, Enter or a click); switched-off mods are written to
//! `rgx.toml` as `disabled_mods` (`rgx_core::mods`) and the game and the
//! editor leave them out. `--mods` opens the panel at start. `--shot` saves a screenshot of the window and exits.
//!
//! When the game was exported without the RPG Maker VX Ace RTP's stock files
//! and no RTP is found (`rgx_core::rtp`), a warning under the buttons links
//! to the download and lets the player choose the RTP's folder, which is
//! remembered as `rtp_dir`. Play then asks to be pressed twice, since the
//! game would close on its first missing file.
//!
//! On start the launcher asks GitHub whether there is a newer release
//! (`check_updates = false` in `rgx.toml` turns that off) and offers to
//! install it (`update`). "Report a problem" in the footer packs the logs
//! and settings into a zip and opens a new GitHub issue (`report`). What the
//! launcher prints goes to `rgx-launcher.log`.

use eframe::egui::{
    self, Align2, Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, Mesh, Pos2, Rect, Sense,
    Stroke, TextureHandle, TextureOptions, Vec2,
};
use rgx_core::{home, rtp};
use std::sync::mpsc::{self, Receiver};

mod report;
mod update;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const LOGO: &[u8] = include_bytes!("../../../mods/rebrand/Graphics/System/RGX_TitleLogo.png");
const GLOW: &[u8] = include_bytes!("../../../mods/rebrand/Graphics/System/RGX_TitleGlow.png");
const FOG: &[u8] = include_bytes!("../../../mods/rebrand/Graphics/System/RGX_TitleFog.png");
const VIGNETTE: &[u8] = include_bytes!("../../../mods/rebrand/Graphics/System/RGX_TitleVignette.png");
const ICON: &[u8] = include_bytes!("../../../packaging/rgx-launcher.png");
const SERIF: &[u8] = include_bytes!("../../../mods/battle_ui/Fonts/NotoSerifDisplay-Medium.ttf");

const SIZE: Vec2 = Vec2::new(760.0, 470.0);
const GOLD: Color32 = Color32::from_rgb(214, 178, 110);
const BONE: Color32 = Color32::from_rgb(236, 228, 212);
const DIM: Color32 = Color32::from_rgb(150, 140, 128);
const INK: Color32 = Color32::from_rgb(9, 7, 11);
const WARN: Color32 = Color32::from_rgb(240, 170, 100);

/// Where the RTP is downloaded from.
const RTP_URL: &str = "https://www.rpgmakerweb.com/run-time-package";
/// How often, in frames, to look again for an RTP installed meanwhile.
const RTP_RECHECK: u32 = 120;

#[derive(Clone, Copy, PartialEq)]
enum Program {
    Game,
    Editor,
}

impl Program {
    const ALL: [Program; 2] = [Program::Game, Program::Editor];

    fn binary(self) -> &'static str {
        match self {
            Program::Game => "rgx-player",
            Program::Editor => "rgx-editor",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Program::Game => "PLAY",
            Program::Editor => "EDITOR",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Program::Game => "Start the game",
            Program::Editor => "Maps, events and lighting",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Program::Game => "P",
            Program::Editor => "E",
        }
    }
}

struct Textures {
    logo: TextureHandle,
    glow: TextureHandle,
    fog: TextureHandle,
    vignette: TextureHandle,
}

/// A spark rising through the window.
struct Ember {
    x: f32,
    y: f32,
    speed: f32,
    sway: f32,
    phase: f32,
    size: f32,
}

struct Launcher {
    home: PathBuf,
    game: Option<PathBuf>,
    tex: Textures,
    selected: Program,
    keep_open: bool,
    status: Option<(String, bool)>,
    started: Instant,
    embers: Vec<Ember>,
    seed: u32,
    shot: Option<(PathBuf, u32, bool)>,
    /// The Mods panel, while it is open.
    mods: Option<ModsPanel>,
    /// The game lacks the RTP's stock files and no RTP was found.
    rtp_missing: bool,
    /// Frames until `rtp_missing` is worked out again.
    rtp_recheck: u32,
    /// Play was pressed once despite the warning; the next press starts.
    play_anyway: bool,
    update: Update,
}

/// Where the update check and install have got to.
enum Update {
    Idle,
    Checking(Receiver<Result<Option<update::Release>, String>>),
    Available(update::Release),
    Installing(update::Release, Receiver<Result<(), String>>),
}

/// The list of mod folders with a switch for each.
struct ModsPanel {
    mods: Vec<rgx_core::mods::Mod>,
    /// What each holds, for the line under its name.
    contents: Vec<String>,
    cursor: usize,
}

impl ModsPanel {
    fn load(home: &Path) -> Self {
        let mods = rgx_core::mods::list(&home.join("mods"));
        let contents = mods.iter().map(|m| contents(&m.dir)).collect();
        ModsPanel { mods, contents, cursor: 0 }
    }
}

/// A mod folder's top-level folders and files, e.g. "Graphics · Lights".
fn contents(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    if names.is_empty() {
        return "empty".into();
    }
    let more = names.len().saturating_sub(5);
    names.truncate(5);
    let mut line = names.join("  ·  ");
    if more > 0 {
        line.push_str(&format!("  ·  {more} more"));
    }
    line
}

fn texture(ctx: &egui::Context, name: &str, png: &[u8], wrap: bool) -> TextureHandle {
    let img = image::load_from_memory(png).expect("built-in image").to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let mut options = TextureOptions::LINEAR;
    if wrap {
        options.wrap_mode = egui::TextureWrapMode::Repeat;
    }
    ctx.load_texture(name, color, options)
}

impl Launcher {
    fn new(ctx: &egui::Context, shot: Option<PathBuf>) -> Self {
        let home = home::dir();
        let game = home::find_game(&home);
        let tex = Textures {
            logo: texture(ctx, "logo", LOGO, false),
            glow: texture(ctx, "glow", GLOW, false),
            fog: texture(ctx, "fog", FOG, true),
            vignette: texture(ctx, "vignette", VIGNETTE, false),
        };
        let mut l = Launcher {
            home,
            game,
            tex,
            selected: Program::Game,
            keep_open: false,
            status: None,
            started: Instant::now(),
            embers: Vec::new(),
            seed: 0x2545_f491,
            shot: shot.map(|p| (p, 0, false)),
            mods: None,
            rtp_missing: false,
            rtp_recheck: 0,
            play_anyway: false,
            update: Update::Idle,
        };
        l.check_rtp();
        if let Ok(dir) = update::install_dir() {
            update::clean_up(&dir);
        }
        if home::setting_bool(&l.home, "check_updates").unwrap_or(true)
            && (l.shot.is_none() || std::env::var_os("RGX_UPDATE_URL").is_some())
        {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(update::check());
            });
            l.update = Update::Checking(rx);
        }
        for _ in 0..36 {
            let mut e = l.new_ember();
            e.y = l.rand() * SIZE.y;
            l.embers.push(e);
        }
        l
    }

    fn rand(&mut self) -> f32 {
        // xorshift: plenty for sparks.
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed % 10_000) as f32 / 10_000.0
    }

    fn new_ember(&mut self) -> Ember {
        Ember {
            x: self.rand() * SIZE.x,
            y: SIZE.y + 10.0 + self.rand() * 40.0,
            speed: 0.25 + self.rand() * 0.6,
            sway: 4.0 + self.rand() * 10.0,
            phase: self.rand() * 6.28,
            size: 1.0 + self.rand() * 1.8,
        }
    }

    /// Works out again whether the game is missing the RTP.
    fn check_rtp(&mut self) {
        let missing = self.game.as_deref().is_some_and(rtp::needed) && rtp::find(&self.home).is_none();
        if self.rtp_missing && !missing {
            self.status = Some(("RTP found.".into(), false));
            self.play_anyway = false;
        }
        self.rtp_missing = missing;
        self.rtp_recheck = RTP_RECHECK;
    }

    fn launch(&mut self, ctx: &egui::Context, program: Program) {
        if program == Program::Game && self.rtp_missing && !self.play_anyway {
            self.play_anyway = true;
            self.status = Some(("The game will close at its first missing file. Press Play again to start anyway.".into(), true));
            return;
        }
        match start(program, &self.home) {
            Ok(()) => {
                if self.keep_open {
                    let what = if program == Program::Game { "the game" } else { "the editor" };
                    self.status = Some((format!("Started {what}."), false));
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Err(e) => self.status = Some((e, true)),
        }
    }

    fn choose_game(&mut self) {
        let Some(dir) = rfd::FileDialog::new().set_title("Choose the game's folder").pick_folder() else {
            return;
        };
        if !home::is_game(&dir) {
            self.status = Some((
                "That folder has no Game.ini with the game's data beside it.".into(),
                true,
            ));
            return;
        }
        match home::remember_game(&self.home, &dir) {
            Ok(()) => {
                self.status = Some(("Game folder saved.".into(), false));
                self.game = Some(dir);
            }
            Err(e) => self.status = Some((format!("Could not save the game folder: {e}"), true)),
        }
        self.check_rtp();
    }

    fn choose_rtp(&mut self) {
        let Some(dir) = rfd::FileDialog::new().set_title("Choose the RPG Maker VX Ace RTP's folder").pick_folder() else {
            return;
        };
        if !rtp::is_rtp(&dir) {
            self.status = Some(("That folder has no Graphics and Audio folders: pick the one holding both.".into(), true));
            return;
        }
        match home::remember(&self.home, rtp::SETTING, &dir) {
            Ok(()) => self.check_rtp(),
            Err(e) => self.status = Some((format!("Could not save the RTP folder: {e}"), true)),
        }
    }

    /// The warning under the buttons when the game needs the RTP, with links
    /// to get it and to point at it.
    fn rtp_warning(&mut self, ui: &mut egui::Ui, center: Pos2, show_text: bool) {
        if show_text {
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                "This copy of the game needs the RPG Maker VX Ace RTP, which was not found.",
                FontId::proportional(13.0),
                WARN,
            );
        }
        let row = Rect::from_center_size(center + Vec2::new(0.0, 24.0), Vec2::new(420.0, 20.0));
        let mut get = false;
        let mut choose = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // Centre the two links in the row.
            let (a, b, sep) = ("Download the RTP", "Choose its folder…", "      ·      ");
            let font = FontId::proportional(12.5);
            let w = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.into(), font.clone(), GOLD).size().x);
            let total = w(a) + w(sep) + w(b);
            ui.add_space(((row.width() - total) / 2.0).max(0.0));
            get = link(ui, a).clicked();
            ui.label(egui::RichText::new(sep).color(DIM).size(12.5));
            choose = link(ui, b).clicked();
        });
        if get {
            open_path(Path::new(RTP_URL));
        }
        if choose {
            self.choose_rtp();
        }
    }

    /// Picks up what the update thread found or did.
    fn poll_update(&mut self, ctx: &egui::Context) {
        match &self.update {
            Update::Checking(rx) => match rx.try_recv() {
                Ok(Ok(Some(release))) => self.update = Update::Available(release),
                Ok(Ok(None)) => self.update = Update::Idle,
                Ok(Err(e)) => {
                    // Offline is normal; just note it in the log.
                    eprintln!("update check failed: {e}");
                    self.update = Update::Idle;
                }
                Err(_) => {}
            },
            Update::Installing(release, rx) => match rx.try_recv() {
                Ok(Ok(())) => {
                    let tag = release.tag.clone();
                    // Start the new launcher and leave.
                    match start_launcher() {
                        Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(e) => self.status = Some((format!("Updated to {tag}; start the launcher again ({e})."), false)),
                    }
                    self.update = Update::Idle;
                }
                Ok(Err(e)) => {
                    eprintln!("update failed: {e}");
                    self.status = Some((format!("Update failed: {e}"), true));
                    self.update = Update::Available(release.clone());
                }
                Err(_) => {}
            },
            _ => {}
        }
    }

    fn install_update(&mut self) {
        let Update::Available(release) = &self.update else { return };
        let release = release.clone();
        let dir = match update::install_dir() {
            Ok(d) => d,
            Err(e) => {
                self.status = Some((format!("Update failed: {e}"), true));
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let job = release.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::install(&job, &dir));
        });
        self.status = None;
        self.update = Update::Installing(release, rx);
    }

    fn report_problem(&mut self) {
        match report::make(&self.home, self.game.as_deref()) {
            Ok(path) => {
                reveal(&path);
                open_path(Path::new(&report::issue_url(&path)));
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.status = Some((format!("Saved {name}: drag it into the issue page that opened."), false));
            }
            Err(e) => self.status = Some((format!("Could not make the report: {e}"), true)),
        }
    }

    /// The update line at the top right: what is new, and the buttons.
    fn update_banner(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let (text, links): (String, bool) = match &self.update {
            Update::Available(r) => (format!("{} is out", r.tag), true),
            Update::Installing(r, _) => (format!("Installing {}…", r.tag), false),
            _ => return,
        };
        let area = Rect::from_min_max(Pos2::new(rect.right() - 420.0, rect.top() + 10.0), Pos2::new(rect.right() - 14.0, rect.top() + 30.0));
        let mut install = false;
        let mut notes = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if links {
                notes = link(ui, "What's new").clicked();
                install = link(ui, "Update now").clicked();
            }
            ui.label(egui::RichText::new(text).color(BONE).size(12.5));
            diamond(ui.painter(), Pos2::new(ui.cursor().right() - 6.0, area.center().y), 3.0, GOLD);
        });
        if notes {
            if let Update::Available(r) = &self.update {
                open_path(Path::new(&r.page));
            }
        }
        if install {
            self.install_update();
        }
    }

    fn open_mods(&mut self) {
        self.mods = Some(ModsPanel::load(&self.home));
        self.status = None;
    }

    fn toggle_mod(&mut self, i: usize) {
        let Some(panel) = &mut self.mods else { return };
        let Some(m) = panel.mods.get_mut(i) else { return };
        match rgx_core::mods::set_enabled(&self.home.join("mods"), &m.name, !m.enabled) {
            Ok(()) => m.enabled = !m.enabled,
            Err(e) => self.status = Some((format!("Could not change {}: {e}", home::SETTINGS_FILE), true)),
        }
    }

    fn mods_keys(&mut self, ctx: &egui::Context) {
        use egui::Key;
        let (up, down, toggle, close) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::W),
                i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::S),
                i.key_pressed(Key::Enter) || i.key_pressed(Key::Space),
                i.key_pressed(Key::Escape) || i.key_pressed(Key::M),
            )
        });
        let Some(panel) = &mut self.mods else { return };
        let n = panel.mods.len();
        if n > 0 {
            if up {
                panel.cursor = (panel.cursor + n - 1) % n;
            }
            if down {
                panel.cursor = (panel.cursor + 1) % n;
            }
        }
        let cursor = panel.cursor;
        if toggle {
            self.toggle_mod(cursor);
        }
        if close {
            self.mods = None;
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        use egui::Key;
        if self.mods.is_some() {
            self.mods_keys(ctx);
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::M)) {
            self.open_mods();
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::U)) {
            self.install_update();
        }
        let (left, right, tab, enter, play, edit, quit) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::A),
                i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::D),
                i.key_pressed(Key::Tab),
                i.key_pressed(Key::Enter) || i.key_pressed(Key::Space),
                i.key_pressed(Key::P),
                i.key_pressed(Key::E),
                i.key_pressed(Key::Escape),
            )
        });
        if left {
            self.selected = Program::Game;
        }
        if right {
            self.selected = Program::Editor;
        }
        if tab {
            self.selected = if self.selected == Program::Game { Program::Editor } else { Program::Game };
        }
        if enter {
            self.launch(ctx, self.selected);
        } else if play {
            self.launch(ctx, Program::Game);
        } else if edit {
            self.launch(ctx, Program::Editor);
        }
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn backdrop(&mut self, painter: &egui::Painter, rect: Rect, t: f32) {
        gradient(painter, rect, Color32::from_rgb(26, 20, 30), INK);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        // A warm glow behind the logo, breathing.
        let pulse = 0.75 + 0.25 * (t * 1.3).sin();
        let glow = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 120.0), Vec2::new(820.0, 250.0));
        painter.image(self.tex.glow.id(), glow, uv, Color32::from_white_alpha((105.0 * pulse) as u8));
        // Two layers of fog drifting at different speeds.
        for (speed, scale, alpha, dy) in [(0.012, 2.4, 46u8, 0.0), (-0.02, 1.6, 34u8, 0.3)] {
            let u = t * speed;
            let w = rect.width() / (256.0 * scale);
            let h = rect.height() / (256.0 * scale);
            let fog_uv = Rect::from_min_max(Pos2::new(u, dy), Pos2::new(u + w, dy + h));
            painter.image(self.tex.fog.id(), rect, fog_uv, Color32::from_white_alpha(alpha));
        }
        // Embers.
        for i in 0..self.embers.len() {
            let e = &mut self.embers[i];
            e.y -= e.speed;
            let x = e.x + (t * 0.9 + e.phase).sin() * e.sway;
            let life = ((rect.height() - e.y) / rect.height()).clamp(0.0, 1.0);
            let fade = (life * 4.0).min(1.0) * (1.0 - life).max(0.0).powf(0.6);
            let flicker = 0.7 + 0.3 * (t * 7.0 + e.phase * 3.0).sin();
            let a = (fade * flicker * 230.0) as u8;
            let p = Pos2::new(rect.left() + x, rect.top() + e.y);
            painter.circle_filled(p, e.size * 2.6, Color32::from_rgba_unmultiplied(255, 120, 40, a / 6));
            painter.circle_filled(p, e.size, Color32::from_rgba_unmultiplied(255, 200, 120, a));
            if e.y < -10.0 {
                self.embers[i] = self.new_ember();
            }
        }
        painter.image(self.tex.vignette.id(), rect, uv, Color32::from_white_alpha(230));
    }

    /// One of the two big buttons. Returns whether it was clicked.
    fn program_button(&mut self, ui: &mut egui::Ui, rect: Rect, program: Program, t: f32) -> bool {
        let id = ui.id().with(program.binary());
        let resp = ui.interact(rect, id, Sense::click());
        if resp.hovered() {
            self.selected = program;
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let on = self.selected == program;
        let lit = ui.ctx().animate_bool_with_time(id, on, 0.18);
        let p = ui.painter();
        let lift = -3.0 * lit;
        let r = rect.translate(Vec2::new(0.0, lift));
        // Shadow, body, gold frame.
        p.rect_filled(r.translate(Vec2::new(0.0, 6.0)).expand(2.0), 4.0, Color32::from_black_alpha(120));
        let top = lerp_color(Color32::from_rgb(30, 24, 32), Color32::from_rgb(62, 44, 30), lit);
        let bottom = lerp_color(Color32::from_rgb(12, 9, 13), Color32::from_rgb(22, 15, 12), lit);
        gradient(p, r, top, bottom);
        let edge = lerp_color(Color32::from_rgba_unmultiplied(214, 178, 110, 70), GOLD, lit);
        p.rect_stroke(r, 2.0, Stroke::new(1.0_f32, edge));
        p.rect_stroke(r.shrink(4.0), 1.0, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(214, 178, 110, (40.0 * lit) as u8)));
        for c in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()] {
            diamond(p, c, 3.5, edge);
        }
        if lit > 0.01 {
            // A soft light sweeping across the selected button.
            let sweep = (t * 0.6).fract();
            let x = r.left() + sweep * (r.width() + 160.0) - 80.0;
            let band = Rect::from_min_max(Pos2::new((x - 60.0).max(r.left() + 1.0), r.top() + 1.0), Pos2::new((x + 60.0).min(r.right() - 1.0), r.bottom() - 1.0));
            if band.width() > 0.0 {
                let a = (26.0 * lit) as u8;
                let mid = Pos2::new(x.clamp(band.left(), band.right()), band.top());
                hgradient(p, Rect::from_min_max(band.left_top(), Pos2::new(mid.x, band.bottom())), Color32::TRANSPARENT, Color32::from_white_alpha(a));
                hgradient(p, Rect::from_min_max(mid, band.right_bottom()), Color32::from_white_alpha(a), Color32::TRANSPARENT);
            }
        }
        let title_color = lerp_color(Color32::from_rgb(196, 186, 172), Color32::from_rgb(255, 236, 196), lit);
        p.text(
            Pos2::new(r.center().x, r.top() + 36.0),
            Align2::CENTER_CENTER,
            program.title(),
            FontId::new(30.0, serif()),
            title_color,
        );
        p.text(
            Pos2::new(r.center().x, r.top() + 68.0),
            Align2::CENTER_CENTER,
            program.blurb(),
            FontId::proportional(13.0),
            lerp_color(DIM, BONE, lit * 0.6),
        );
        p.text(
            Pos2::new(r.right() - 12.0, r.bottom() - 10.0),
            Align2::RIGHT_BOTTOM,
            program.key(),
            FontId::monospace(10.0),
            Color32::from_rgba_unmultiplied(214, 178, 110, (60.0 + 120.0 * lit) as u8),
        );
        resp.clicked()
    }

    /// The Mods panel, over everything but the footer.
    fn mods_panel(&mut self, ui: &mut egui::Ui, area: Rect, t: f32) {
        // Swallow clicks meant for the buttons underneath.
        ui.interact(area, ui.id().with("mods-veil"), Sense::click());
        let p = ui.painter_at(area);
        p.rect_filled(area, 0.0, Color32::from_black_alpha(190));
        let panel = Rect::from_center_size(area.center(), Vec2::new(560.0, area.height() - 40.0));
        p.rect_filled(panel.translate(Vec2::new(0.0, 6.0)), 4.0, Color32::from_black_alpha(140));
        gradient(&p, panel, Color32::from_rgb(28, 22, 30), Color32::from_rgb(10, 8, 12));
        p.rect_stroke(panel, 2.0, Stroke::new(1.0_f32, GOLD.gamma_multiply(0.8)));
        for c in [panel.left_top(), panel.right_top(), panel.left_bottom(), panel.right_bottom()] {
            diamond(&p, c, 3.5, GOLD);
        }
        p.text(Pos2::new(panel.left() + 22.0, panel.top() + 24.0), Align2::LEFT_CENTER, "MODS", FontId::new(22.0, serif()), BONE);
        p.text(
            Pos2::new(panel.left() + 22.0, panel.top() + 46.0),
            Align2::LEFT_CENTER,
            "Loaded over the game in this order. Changes apply the next time the game or editor starts.",
            FontId::proportional(11.5),
            DIM,
        );
        let head = Rect::from_min_max(Pos2::new(panel.right() - 190.0, panel.top() + 12.0), Pos2::new(panel.right() - 18.0, panel.top() + 36.0));
        let mut close = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(head).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if link(ui, "Done").clicked() {
                close = true;
            }
            if link(ui, "Open folder").clicked() {
                let mods = self.home.join("mods");
                let _ = std::fs::create_dir_all(&mods);
                open_path(&mods);
            }
        });
        let list = Rect::from_min_max(Pos2::new(panel.left() + 12.0, panel.top() + 62.0), Pos2::new(panel.right() - 12.0, panel.bottom() - 12.0));
        p.hline(list.x_range(), list.top() - 2.0, Stroke::new(1.0_f32, GOLD.gamma_multiply(0.3)));
        let mut toggled = None;
        let mut hovered = None;
        {
            let state = self.mods.as_ref().expect("panel open");
            if state.mods.is_empty() {
                p.text(list.center(), Align2::CENTER_CENTER, "No mods yet: put mod folders in the mods folder.", FontId::proportional(13.0), DIM);
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (i, m) in state.mods.iter().enumerate() {
                        let (row, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
                        if resp.hovered() {
                            hovered = Some(i);
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            toggled = Some(i);
                        }
                        let rp = ui.painter();
                        let focus = i == state.cursor;
                        if focus {
                            hgradient(rp, row, Color32::from_rgba_unmultiplied(120, 84, 36, 120), Color32::TRANSPARENT);
                            rp.vline(row.left(), row.y_range(), Stroke::new(2.0_f32, GOLD));
                        }
                        let on = ui.ctx().animate_bool_with_time(ui.id().with(("mod", &m.name)), m.enabled, 0.15);
                        // The switch.
                        let sw = Rect::from_center_size(Pos2::new(row.right() - 40.0, row.center().y), Vec2::new(40.0, 20.0));
                        let track = lerp_color(Color32::from_rgb(48, 40, 46), Color32::from_rgb(150, 110, 50), on);
                        rp.rect_filled(sw, 10.0, track);
                        rp.rect_stroke(sw, 10.0, Stroke::new(1.0_f32, lerp_color(Color32::from_rgb(90, 80, 86), GOLD, on)));
                        let knob = Pos2::new(sw.left() + 10.0 + on * 20.0, sw.center().y);
                        rp.circle_filled(knob, 7.5, lerp_color(Color32::from_rgb(150, 140, 136), Color32::from_rgb(255, 236, 196), on));
                        rp.text(
                            Pos2::new(sw.left() - 10.0, sw.center().y),
                            Align2::RIGHT_CENTER,
                            if m.enabled { "On" } else { "Off" },
                            FontId::proportional(11.0),
                            lerp_color(DIM, BONE, on),
                        );
                        let name_color = lerp_color(Color32::from_rgb(130, 122, 116), BONE, on.max(0.35));
                        rp.text(Pos2::new(row.left() + 16.0, row.top() + 15.0), Align2::LEFT_CENTER, &m.name, FontId::new(17.0, serif()), name_color);
                        rp.text(
                            Pos2::new(row.left() + 16.0, row.top() + 33.0),
                            Align2::LEFT_CENTER,
                            &state.contents[i],
                            FontId::proportional(11.0),
                            DIM.gamma_multiply(0.6 + 0.4 * on),
                        );
                        rp.hline(row.x_range(), row.bottom(), Stroke::new(1.0_f32, Color32::from_white_alpha(10)));
                    }
                });
            });
        }
        let _ = t;
        if let Some(i) = hovered {
            if let Some(panel) = &mut self.mods {
                if ui.ctx().input(|i| i.pointer.delta() != Vec2::ZERO) {
                    panel.cursor = i;
                }
            }
        }
        if let Some(i) = toggled {
            if let Some(panel) = &mut self.mods {
                panel.cursor = i;
            }
            self.toggle_mod(i);
        }
        if close {
            self.mods = None;
        }
    }

    fn drive_shot(&mut self, ctx: &egui::Context) {
        let Some((path, frames, requested)) = &mut self.shot else { return };
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [w, h] = image.size;
            match image::save_buffer(&*path, image.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                Ok(()) => println!("saved {}", path.display()),
                Err(e) => eprintln!("could not save {}: {e}", path.display()),
            }
            self.shot = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        *frames += 1;
        if !*requested && *frames >= 90 {
            *requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
    }
}

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let t = self.started.elapsed().as_secs_f32();
        self.poll_update(ctx);
        self.rtp_recheck = self.rtp_recheck.saturating_sub(1);
        if self.rtp_recheck == 0 {
            self.check_rtp();
        }
        self.keys(ctx);
        egui::CentralPanel::default().frame(egui::Frame::none().fill(INK)).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.backdrop(&painter, rect, t);

            // The wordmark, fading in.
            let appear = (t / 0.8).min(1.0);
            let logo_w = 560.0;
            let logo = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 118.0 - 6.0 * (1.0 - appear)), Vec2::new(logo_w, logo_w / 4.0));
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            painter.image(self.tex.logo.id(), logo, uv, Color32::from_white_alpha((255.0 * appear) as u8));
            let rule_y = logo.bottom() + 10.0;
            let cx = rect.center().x;
            hgradient(&painter, Rect::from_min_max(Pos2::new(cx - 200.0, rule_y), Pos2::new(cx, rule_y + 1.0)), Color32::TRANSPARENT, GOLD.gamma_multiply(0.7));
            hgradient(&painter, Rect::from_min_max(Pos2::new(cx, rule_y), Pos2::new(cx + 200.0, rule_y + 1.0)), GOLD.gamma_multiply(0.7), Color32::TRANSPARENT);
            diamond(&painter, Pos2::new(cx, rule_y + 0.5), 3.0, GOLD);

            // The two programs.
            let bw = 250.0;
            let bh = 96.0;
            let gap = 28.0;
            let top = rule_y + 34.0;
            for (i, program) in Program::ALL.into_iter().enumerate() {
                let x = cx - bw - gap / 2.0 + i as f32 * (bw + gap);
                let r = Rect::from_min_size(Pos2::new(x, top), Vec2::new(bw, bh));
                if self.program_button(ui, r, program, t) {
                    self.launch(ctx, program);
                }
            }

            // The footer: which game, and where things are.
            let foot = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 44.0), rect.right_bottom());
            painter.rect_filled(foot, 0.0, Color32::from_black_alpha(150));
            painter.hline(foot.x_range(), foot.top(), Stroke::new(1.0_f32, GOLD.gamma_multiply(0.35)));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(foot.shrink2(Vec2::new(18.0, 10.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            child.spacing_mut().item_spacing.x = 14.0;
            let (label, color) = match &self.game {
                Some(dir) => (format!("Game: {}", short(dir, 38)), DIM),
                None => ("No game found yet".to_string(), Color32::from_rgb(230, 140, 110)),
            };
            child.label(egui::RichText::new(label).color(color).size(12.5));
            let pick = if self.game.is_some() { "Change…" } else { "Choose folder…" };
            if link(&mut child, pick).clicked() {
                self.choose_game();
            }
            child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.label(egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).color(DIM.gamma_multiply(0.7)).size(11.0));
                if link(ui, "Settings").clicked() {
                    let file = self.home.join(home::SETTINGS_FILE);
                    let target = if file.is_file() { file } else { self.home.clone() };
                    open_path(&target);
                }
                if link(ui, "Report a problem").clicked() {
                    self.report_problem();
                }
                if link(ui, "Mods").clicked() {
                    if self.mods.is_some() {
                        self.mods = None;
                    } else {
                        self.open_mods();
                    }
                }
                ui.checkbox(&mut self.keep_open, egui::RichText::new("Keep open").color(DIM).size(12.0));
            });

            self.update_banner(ui, rect);

            if self.mods.is_some() {
                let area = Rect::from_min_max(rect.min, Pos2::new(rect.right(), foot.top()));
                self.mods_panel(ui, area, t);
            }

            // Messages go under the buttons, or at the foot of the Mods panel.
            let status_y = if self.mods.is_some() { foot.top() - 34.0 } else { top + bh + 30.0 };
            let warn = self.rtp_missing && self.mods.is_none();
            if warn {
                self.rtp_warning(ui, Pos2::new(cx, status_y - 4.0), self.status.is_none());
            }
            if let Some((text, error)) = &self.status {
                let status_y = if warn { status_y - 4.0 } else { status_y };
                let color = if *error { Color32::from_rgb(240, 130, 110) } else { Color32::from_rgb(170, 220, 160) };
                painter.text(Pos2::new(cx, status_y), Align2::CENTER_CENTER, text, FontId::proportional(13.0), color);
            } else if self.mods.is_some() {
                painter.text(
                    Pos2::new(cx, status_y),
                    Align2::CENTER_CENTER,
                    "Up / Down to choose      Enter to switch      Esc to close",
                    FontId::proportional(11.5),
                    DIM.gamma_multiply(0.75),
                );
            } else if !warn {
                painter.text(
                    Pos2::new(cx, top + bh + 30.0),
                    Align2::CENTER_CENTER,
                    "Left / Right to choose      Enter to start      M for mods      Esc to quit",
                    FontId::proportional(11.5),
                    DIM.gamma_multiply(0.75),
                );
            }
        });
        self.drive_shot(ctx);
        ctx.request_repaint();
    }
}

/// Starts `program` from beside the launcher (else from the PATH) in the
/// home folder.
fn start(program: Program, home: &Path) -> Result<(), String> {
    let name = format!("{}{}", program.binary(), std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(&name)));
    let path = beside.filter(|p| p.is_file()).unwrap_or_else(|| PathBuf::from(&name));
    Command::new(&path)
        .current_dir(home)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start {}: {e}", path.display()))
}

/// Starts the launcher from beside this one, after an update replaced it.
fn start_launcher() -> Result<(), String> {
    let dir = update::install_dir()?;
    let path = dir.join(format!("rgx-launcher{}", std::env::consts::EXE_SUFFIX));
    Command::new(&path).current_dir(home::dir()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Shows `path` selected in the file manager (its folder, off Windows).
fn reveal(path: &Path) {
    if cfg!(windows) {
        let _ = Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    } else if let Some(dir) = path.parent() {
        open_path(dir);
    }
}

fn serif() -> FontFamily {
    FontFamily::Name("serif".into())
}

fn link(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let resp = ui.add(egui::Label::new(egui::RichText::new(text).color(GOLD).size(12.5)).sense(Sense::click()));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let r = resp.rect;
        ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0_f32, GOLD.gamma_multiply(0.6)));
    }
    resp
}

/// `path` cut from the left to about `max` characters.
fn short(path: &Path, max: usize) -> String {
    let s = path.display().to_string();
    let n = s.chars().count();
    if n <= max {
        s
    } else {
        format!("…{}", s.chars().skip(n - max + 1).collect::<String>())
    }
}

/// Opens a file or folder with the desktop's own program for it.
fn open_path(path: &Path) {
    let result = if cfg!(windows) {
        Command::new("explorer").arg(path).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(path).spawn()
    } else {
        Command::new("xdg-open").arg(path).spawn()
    };
    if let Err(e) = result {
        eprintln!("could not open {}: {e}", path.display());
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

/// A rectangle shaded from `top` to `bottom`.
fn gradient(p: &egui::Painter, r: Rect, top: Color32, bottom: Color32) {
    quad(p, r, [top, top, bottom, bottom]);
}

/// A rectangle shaded from `left` to `right`.
fn hgradient(p: &egui::Painter, r: Rect, left: Color32, right: Color32) {
    quad(p, r, [left, right, left, right]);
}

/// Corners in the order top-left, top-right, bottom-left, bottom-right.
fn quad(p: &egui::Painter, r: Rect, c: [Color32; 4]) {
    let mut m = Mesh::default();
    m.colored_vertex(r.left_top(), c[0]);
    m.colored_vertex(r.right_top(), c[1]);
    m.colored_vertex(r.left_bottom(), c[2]);
    m.colored_vertex(r.right_bottom(), c[3]);
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    p.add(egui::Shape::mesh(m));
}

fn diamond(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let pts = vec![Pos2::new(c.x, c.y - r), Pos2::new(c.x + r, c.y), Pos2::new(c.x, c.y + r), Pos2::new(c.x - r, c.y)];
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("serif".into(), FontData::from_static(SERIF));
    fonts.families.insert(serif(), vec!["serif".into()]);
    ctx.set_fonts(fonts);
}

fn main() -> eframe::Result<()> {
    rgx_core::sessionlog::start(&home::dir(), "rgx-launcher");
    let mut shot = None;
    let mut open_mods = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--shot" => shot = args.next().map(PathBuf::from),
            "--mods" => open_mods = true,
            "--start" => {
                let program = match args.next().as_deref() {
                    Some("game") => Program::Game,
                    Some("editor") => Program::Editor,
                    other => {
                        eprintln!("--start needs game or editor, not {other:?}");
                        std::process::exit(2);
                    }
                };
                if let Err(e) = start(program, &home::dir()) {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
                return Ok(());
            }
            "--update" => {
                let code = match update::check().and_then(|found| match found {
                    Some(r) => update::install_dir().and_then(|dir| update::install(&r, &dir)).map(|()| Some(r.tag)),
                    None => Ok(None),
                }) {
                    Ok(Some(tag)) => {
                        eprintln!("updated to {tag}");
                        0
                    }
                    Ok(None) => {
                        eprintln!("already up to date ({})", env!("CARGO_PKG_VERSION"));
                        0
                    }
                    Err(e) => {
                        eprintln!("update failed: {e}");
                        1
                    }
                };
                rgx_core::sessionlog::finish();
                std::process::exit(code);
            }
            "--help" | "-h" => {
                println!("usage: rgx-launcher [--start game|editor] [--update] [--mods] [--shot <file.png>]");
                return Ok(());
            }
            other => eprintln!("ignoring {other:?}"),
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Black Souls RE")
            .with_app_id("rgx-launcher")
            .with_inner_size(SIZE)
            .with_min_inner_size(SIZE)
            .with_max_inner_size(SIZE)
            .with_resizable(false)
            .with_icon(eframe::icon_data::from_png_bytes(ICON).unwrap_or_default()),
        ..Default::default()
    };
    eframe::run_native(
        "Black Souls RE",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let mut launcher = Launcher::new(&cc.egui_ctx, shot);
            if open_mods {
                launcher.open_mods();
            }
            Ok(Box::new(launcher))
        }),
    )
}
