//! `rgx.toml`: the player's settings file (see `rgx_core::home`).
//!
//! Every setting is optional. A value of the wrong type or out of range is
//! reported and replaced by its default, and names the player does not know
//! are reported and ignored, so an old or hand-edited file never stops the
//! game from starting.

use rgx_core::screen::Fit;
use std::path::Path;
use toml_edit::{DocumentMut, Item};

pub const FILE_NAME: &str = rgx_core::home::SETTINGS_FILE;

/// Written when no settings file exists yet.
pub const DEFAULT_FILE: &str = r#"# rgx player settings. Delete this file to get the defaults back.
# Command-line options override these for one run without changing the file.

# The game's folder, if it is not in a "game" folder next to the player.
# Filled in when you pick the folder on first start.
# game_dir = ""

# The RPG Maker VX Ace RTP's folder, for a game that needs its stock files.
# Found by itself when installed; the launcher sets this when you pick one.
# rtp_dir = ""

# Whether the launcher looks for a newer version when it starts.
check_updates = true

# Folders in mods/ that are switched off, by name, e.g. ["battle_ui"].
# The launcher's Mods panel sets this.
disabled_mods = []

# Start in borderless fullscreen (F11 or Alt+Enter toggles it).
fullscreen = false

# How the game's screen fills the window (F10 cycles it):
#   "letterbox" - as large as possible, keeping the shape, black bars around it
#   "integer"   - the largest whole multiple that fits; sharpest pixels
#   "stretch"   - fill the whole window
scaling = "letterbox"

# Smooth motion between the game's frames on fast displays (F4 toggles it).
interpolation = true

# Wait for the display's refresh. Turning it off may tear but lowers latency.
vsync = true

# How finely text and window contents are drawn: 1 is the game's own pixels,
# up to 4. 0 or "auto" picks from the window's height when the game starts.
text_scale = "auto"

# Window size in pixels. 0 picks a multiple of 640x480 that fits the screen.
window_width = 0
window_height = 0

# Widen the game's screen to the shape of the window instead of adding black
# bars: the same size as before, with more of the map visible at the sides.
# Decided when the game starts, from the monitor (fullscreen) or the window.
widescreen = true

# Start without sound.
mute = false

# Show frame rates in the window title (F2 toggles it).
fps_overlay = false

# Mouse: point at menu items to select them, left click confirms or advances
# a message, right click cancels; on the map, left click walks to a tile (and
# talks to or examines what is there) and right click opens the menu. The
# wheel scrolls lists. false leaves the game to the keyboard and gamepads.
mouse = true

# Walk with W A S D as well as the arrow keys. The buttons that sat on those
# keys move: Z (D) to F, R (W) to E, X (A) to C, Y (S) to V; L stays on Q.
# false gives RPG Maker's classic layout: A = X, S = Y, D = Z, Q = L, W = R.
# Keys bound in [keys] below always win over these defaults.
wasd = true

# Rebind the game's buttons. Each entry replaces that button's default keys.
# Key names are physical key codes: "KeyZ", "Enter", "Space", "ArrowUp",
# "ShiftLeft", "Numpad0", "F5" and so on. Buttons: DOWN LEFT RIGHT UP A B C X
# Y Z L R SHIFT CTRL ALT F5 F6 F7 F8 F9. Defaults: arrows (and WASD) move,
# Z / Enter / Space confirm (C), X / Esc / Numpad0 cancel (B), Shift dashes (A).
# Press F1 in game to list the current bindings.
[keys]
# C = ["KeyZ", "Enter", "Space"]
# B = ["KeyX", "Escape", "Numpad0", "Insert"]
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextScale {
    /// Chosen from the window height when the game starts.
    Auto,
    Fixed(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub fullscreen: bool,
    pub scaling: Fit,
    pub interpolation: bool,
    pub vsync: bool,
    pub text_scale: TextScale,
    /// Physical pixels; None picks a size from the monitor.
    pub window_size: Option<(u32, u32)>,
    pub mute: bool,
    pub widescreen: bool,
    pub fps_overlay: bool,
    /// Mouse input reaches the game.
    pub mouse: bool,
    /// W A S D walk; the classic buttons on those keys move elsewhere.
    pub wasd: bool,
    /// Button name and key names, as written in `[keys]`.
    pub keys: Vec<(String, Vec<String>)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            fullscreen: false,
            scaling: Fit::Letterbox,
            interpolation: true,
            vsync: true,
            text_scale: TextScale::Auto,
            window_size: None,
            mute: false,
            widescreen: true,
            fps_overlay: false,
            mouse: true,
            wasd: true,
            keys: Vec::new(),
        }
    }
}

pub fn fit_name(fit: Fit) -> &'static str {
    match fit {
        Fit::Letterbox => "letterbox",
        Fit::Integer => "integer",
        Fit::Stretch => "stretch",
    }
}

pub fn parse_fit(name: &str) -> Option<Fit> {
    match name.trim().to_ascii_lowercase().as_str() {
        "letterbox" => Some(Fit::Letterbox),
        "integer" => Some(Fit::Integer),
        "stretch" => Some(Fit::Stretch),
        _ => None,
    }
}

/// Reads `text_scale` from a number or "auto".
pub fn parse_text_scale(value: &str) -> Option<TextScale> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("auto") {
        return Some(TextScale::Auto);
    }
    match value.parse::<u32>().ok()? {
        0 => Some(TextScale::Auto),
        n @ 1..=4 => Some(TextScale::Fixed(n)),
        _ => None,
    }
}

const KNOWN: &[&str] = &[
    "game_dir",
    "rtp_dir",
    "check_updates",
    "disabled_mods",
    "fullscreen",
    "scaling",
    "interpolation",
    "vsync",
    "text_scale",
    "window_width",
    "window_height",
    "mute",
    "widescreen",
    "fps_overlay",
    "mouse",
    "wasd",
    "keys",
];

/// The result of reading a settings file.
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    /// One line per problem found; the game still starts.
    pub warnings: Vec<String>,
    /// False when the file could not be parsed, so it must not be rewritten.
    pub writable: bool,
}

pub fn parse(text: &str) -> Loaded {
    let mut s = Settings::default();
    let mut warnings = Vec::new();
    let doc = match text.parse::<DocumentMut>() {
        Ok(doc) => doc,
        Err(e) => {
            let first = e.to_string().lines().next().unwrap_or_default().to_string();
            warnings.push(format!("{FILE_NAME} is not valid TOML ({first}); using defaults"));
            return Loaded { settings: s, warnings, writable: false };
        }
    };

    let mut bad = |key: &str, expected: &str, default: String| {
        warnings.push(format!("{FILE_NAME}: `{key}` should be {expected}; using {default}"));
    };
    let get_bool = |key: &str, slot: &mut bool, bad: &mut dyn FnMut(&str, &str, String)| {
        if let Some(item) = doc.get(key) {
            match item.as_bool() {
                Some(v) => *slot = v,
                None => bad(key, "true or false", slot.to_string()),
            }
        }
    };
    get_bool("fullscreen", &mut s.fullscreen, &mut bad);
    get_bool("interpolation", &mut s.interpolation, &mut bad);
    get_bool("vsync", &mut s.vsync, &mut bad);
    get_bool("mute", &mut s.mute, &mut bad);
    get_bool("widescreen", &mut s.widescreen, &mut bad);
    get_bool("fps_overlay", &mut s.fps_overlay, &mut bad);
    get_bool("mouse", &mut s.mouse, &mut bad);
    get_bool("wasd", &mut s.wasd, &mut bad);

    if let Some(item) = doc.get("scaling") {
        match item.as_str().and_then(parse_fit) {
            Some(fit) => s.scaling = fit,
            None => bad("scaling", "\"letterbox\", \"integer\" or \"stretch\"", "\"letterbox\"".into()),
        }
    }

    if let Some(item) = doc.get("text_scale") {
        let parsed = match (item.as_integer(), item.as_str()) {
            (Some(n), _) if (0..=4).contains(&n) => parse_text_scale(&n.to_string()),
            (_, Some(text)) => parse_text_scale(text),
            _ => None,
        };
        match parsed {
            Some(scale) => s.text_scale = scale,
            None => bad("text_scale", "1 to 4, or 0 / \"auto\"", "\"auto\"".into()),
        }
    }

    let mut dimension = |key: &str| -> u32 {
        let Some(item) = doc.get(key) else { return 0 };
        match item.as_integer() {
            Some(n) if (0..=16384).contains(&n) => n as u32,
            _ => {
                bad(key, "a whole number of pixels (0 = automatic)", "0".into());
                0
            }
        }
    };
    let (w, h) = (dimension("window_width"), dimension("window_height"));
    match (w, h) {
        (0, 0) => {}
        (w, h) if w > 0 && h > 0 => s.window_size = Some((w, h)),
        _ => warnings.push(format!(
            "{FILE_NAME}: set both `window_width` and `window_height`, or neither; using an automatic size"
        )),
    }

    if let Some(item) = doc.get("keys") {
        match item.as_table_like() {
            Some(table) => {
                for (button, value) in table.iter() {
                    match key_list(value) {
                        Some(keys) => s.keys.push((button.to_string(), keys)),
                        None => warnings.push(format!(
                            "{FILE_NAME}: [keys] {button} should be a key name or a list of key names; ignored"
                        )),
                    }
                }
            }
            None => warnings.push(format!("{FILE_NAME}: `keys` should be a table; ignored")),
        }
    }

    for (key, _) in doc.iter() {
        if !KNOWN.contains(&key) {
            warnings.push(format!("{FILE_NAME}: unknown setting `{key}` ignored"));
        }
    }

    Loaded { settings: s, warnings, writable: true }
}

fn key_list(item: &Item) -> Option<Vec<String>> {
    if let Some(one) = item.as_str() {
        return Some(vec![one.to_string()]);
    }
    let array = item.as_array()?;
    array.iter().map(|v| v.as_str().map(str::to_string)).collect()
}

/// Reads the settings file, creating it with defaults when it is missing.
pub fn load_or_create(path: &Path, create: bool) -> Loaded {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut loaded = parse(DEFAULT_FILE);
            if create {
                if let Err(e) = std::fs::write(path, DEFAULT_FILE) {
                    loaded.warnings.push(format!("could not create {}: {e}", path.display()));
                }
            }
            loaded
        }
        Err(e) => {
            let mut loaded = parse("");
            loaded.warnings.push(format!("could not read {}: {e}; using defaults", path.display()));
            loaded.writable = false;
            loaded
        }
    }
}

/// A value changed while playing that goes back into the file.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Bool(&'static str, bool),
    Text(&'static str, &'static str),
}

/// `text` with `changes` applied, keeping its comments and layout.
/// None when the text is not valid TOML.
pub fn apply_changes(text: &str, changes: &[Change]) -> Option<String> {
    let mut doc = text.parse::<DocumentMut>().ok()?;
    for change in changes {
        let (key, value) = match change {
            Change::Bool(key, v) => (*key, toml_edit::value(*v)),
            Change::Text(key, v) => (*key, toml_edit::value(*v)),
        };
        // Replacing only the value keeps any comment written beside it.
        match doc.get_mut(key).and_then(Item::as_value_mut) {
            Some(slot) => {
                let decor = slot.decor().clone();
                *slot = value.into_value().ok()?;
                *slot.decor_mut() = decor;
            }
            None => doc[key] = value,
        }
    }
    Some(doc.to_string())
}

/// Writes `changes` into the file at `path`, re-reading it first so edits
/// made while the game was running are kept.
pub fn save_changes(path: &Path, changes: &[Change]) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_FILE.to_string(),
        Err(e) => return Err(e.to_string()),
    };
    let updated = apply_changes(&text, changes).ok_or("the file is not valid TOML; left as it is")?;
    std::fs::write(path, updated).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_gives_defaults() {
        let loaded = parse(DEFAULT_FILE);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.writable);
    }

    #[test]
    fn empty_file_gives_defaults() {
        let loaded = parse("");
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.settings, Settings::default());
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let loaded = parse("scaling = \"integer\"\nmute = true\ntext_scale = 3\n");
        let s = loaded.settings;
        assert_eq!(s.scaling, Fit::Integer);
        assert!(s.mute);
        assert_eq!(s.text_scale, TextScale::Fixed(3));
        assert!(s.interpolation && s.vsync && !s.fullscreen);
        assert!(loaded.warnings.is_empty());
    }

    #[test]
    fn unknown_keys_are_not_an_error() {
        let loaded = parse("fullscreen = true\nshader = \"crt\"\n[extra]\nx = 1\n");
        assert!(loaded.settings.fullscreen);
        assert_eq!(loaded.warnings.len(), 2);
        assert!(loaded.warnings[0].contains("shader"));
    }

    #[test]
    fn bad_values_fall_back_with_a_warning() {
        let loaded = parse(
            "fullscreen = \"yes\"\nscaling = \"zoom\"\ntext_scale = 9\nwindow_width = -5\nvsync = false\n",
        );
        let s = &loaded.settings;
        assert!(!s.fullscreen);
        assert_eq!(s.scaling, Fit::Letterbox);
        assert_eq!(s.text_scale, TextScale::Auto);
        assert_eq!(s.window_size, None);
        assert!(!s.vsync, "good values next to bad ones still apply");
        assert_eq!(loaded.warnings.len(), 4, "{:?}", loaded.warnings);
    }

    #[test]
    fn mouse_and_wasd() {
        let s = parse("").settings;
        assert!(s.mouse && s.wasd, "both on by default");
        let s = parse("mouse = false\nwasd = false").settings;
        assert!(!s.mouse && !s.wasd);
        assert_eq!(parse("wasd = 1").warnings.len(), 1);
    }

    #[test]
    fn text_scale_forms() {
        assert_eq!(parse("text_scale = 0").settings.text_scale, TextScale::Auto);
        assert_eq!(parse("text_scale = \"auto\"").settings.text_scale, TextScale::Auto);
        assert_eq!(parse("text_scale = \"2\"").settings.text_scale, TextScale::Fixed(2));
        assert_eq!(parse("text_scale = 4").settings.text_scale, TextScale::Fixed(4));
    }

    #[test]
    fn window_size_needs_both() {
        let s = parse("window_width = 1280\nwindow_height = 960").settings;
        assert_eq!(s.window_size, Some((1280, 960)));
        let loaded = parse("window_width = 1280");
        assert_eq!(loaded.settings.window_size, None);
        assert_eq!(loaded.warnings.len(), 1);
    }

    #[test]
    fn keys_table() {
        let loaded = parse("[keys]\nC = [\"KeyZ\", \"Enter\"]\nB = \"KeyX\"\nX = 5\n");
        assert_eq!(
            loaded.settings.keys,
            vec![
                ("C".to_string(), vec!["KeyZ".to_string(), "Enter".to_string()]),
                ("B".to_string(), vec!["KeyX".to_string()]),
            ]
        );
        assert_eq!(loaded.warnings.len(), 1);
    }

    #[test]
    fn invalid_toml_is_not_writable() {
        let loaded = parse("fullscreen = = true");
        assert!(!loaded.writable);
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(apply_changes("fullscreen = = true", &[Change::Bool("fullscreen", true)]), None);
    }

    #[test]
    fn changes_keep_comments_and_add_missing_keys() {
        let text = "# mine\nfullscreen = false # keep me\nmute = true\n";
        let out = apply_changes(
            text,
            &[Change::Bool("fullscreen", true), Change::Text("scaling", "integer")],
        )
        .unwrap();
        assert!(out.contains("# mine"));
        assert!(out.contains("fullscreen = true # keep me"), "{out}");
        assert!(out.contains("mute = true"));
        let s = parse(&out).settings;
        assert!(s.fullscreen && s.mute);
        assert_eq!(s.scaling, Fit::Integer);
    }

    #[test]
    fn load_create_and_save() {
        let dir = std::env::temp_dir().join(format!("rgx-settings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);

        let loaded = load_or_create(&path, false);
        assert!(!path.exists(), "not created when asked not to");
        assert_eq!(loaded.settings, Settings::default());

        load_or_create(&path, true);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_FILE);

        save_changes(&path, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_FILE, "no changes, no rewrite");

        save_changes(&path, &[Change::Text("scaling", "stretch"), Change::Bool("fullscreen", true)]).unwrap();
        let reloaded = load_or_create(&path, true);
        assert!(reloaded.warnings.is_empty());
        assert_eq!(reloaded.settings.scaling, Fit::Stretch);
        assert!(reloaded.settings.fullscreen);

        std::fs::write(&path, "broken = = toml").unwrap();
        assert!(save_changes(&path, &[Change::Bool("fullscreen", false)]).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken = = toml", "left alone");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changes_to_default_file_round_trip() {
        let out = apply_changes(DEFAULT_FILE, &[Change::Bool("interpolation", false)]).unwrap();
        let loaded = parse(&out);
        assert!(loaded.warnings.is_empty());
        assert!(!loaded.settings.interpolation);
        assert!(out.contains("# Smooth motion"));
    }
}
