//! Where the programs keep their files, and where the game is.
//!
//! Run from a source checkout, everything lives in the working directory:
//! `rgx.toml`, `mods/`, `saves/` and usually `game/`. A downloaded build is
//! often started by double-clicking, with some unrelated working directory,
//! so it falls back to the folder the program itself is in.

use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item};

/// The settings file, shared by the player and the editor.
pub const SETTINGS_FILE: &str = "rgx.toml";

/// The folder holding `rgx.toml`, `mods/` and `saves/`.
pub fn dir() -> PathBuf {
    let cwd = std::env::current_dir().ok();
    if let Some(cwd) = &cwd {
        if is_home(cwd) {
            return cwd.clone();
        }
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok().or(Some(exe)))
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    exe_dir.or(cwd).unwrap_or_else(|| PathBuf::from("."))
}

/// Whether `dir` already holds this program's files.
fn is_home(dir: &Path) -> bool {
    ["game", "mods", "saves", SETTINGS_FILE].iter().any(|name| dir.join(name).exists())
}

/// Whether `dir` is an RPG Maker VX Ace game: a `Game.ini` beside either the
/// encrypted archive or a `Data` folder.
pub fn is_game(dir: &Path) -> bool {
    dir.join("Game.ini").is_file() && (dir.join("Game.rgss3a").is_file() || dir.join("Data").is_dir())
}

/// The game folder, in order: `game/` in `home`, `home` itself (the program
/// copied into the game's folder), then the folder remembered in `rgx.toml`.
pub fn find_game(home: &Path) -> Option<PathBuf> {
    let candidates = [Some(home.join("game")), Some(home.to_path_buf()), remembered_game(home)];
    candidates.into_iter().flatten().find(|d| is_game(d))
}

/// The `game_dir` written in `home`'s `rgx.toml`, if any.
pub fn remembered_game(home: &Path) -> Option<PathBuf> {
    remembered(home, "game_dir")
}

/// Writes `game_dir` into `home`'s `rgx.toml`, keeping everything else in it.
pub fn remember_game(home: &Path, game: &Path) -> Result<(), String> {
    remember(home, "game_dir", game)
}

/// A folder written under the top-level `key` in `home`'s `rgx.toml`,
/// relative to `home` unless it is absolute.
pub fn remembered(home: &Path, key: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(home.join(SETTINGS_FILE)).ok()?;
    let doc = text.parse::<DocumentMut>().ok()?;
    let dir = doc.get(key)?.as_str()?.trim();
    (!dir.is_empty()).then(|| home.join(dir))
}

/// A true/false setting at the top level of `home`'s `rgx.toml`, if set.
pub fn setting_bool(home: &Path, key: &str) -> Option<bool> {
    let text = std::fs::read_to_string(home.join(SETTINGS_FILE)).ok()?;
    let doc = text.parse::<DocumentMut>().ok()?;
    doc.get(key)?.as_bool()
}

/// Writes `dir` under the top-level `key` in `home`'s `rgx.toml`, keeping
/// everything else in it.
pub fn remember(home: &Path, key: &str, dir: &Path) -> Result<(), String> {
    let path = home.join(SETTINGS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc = text.parse::<DocumentMut>().map_err(|_| format!("{SETTINGS_FILE} is not valid TOML"))?;
    let value = toml_edit::value(dir.to_string_lossy().as_ref());
    match doc.get_mut(key).and_then(Item::as_value_mut) {
        Some(slot) => {
            let decor = slot.decor().clone();
            *slot = value.into_value().map_err(|_| "bad value".to_string())?;
            *slot.decor_mut() = decor;
        }
        None => doc[key] = value,
    }
    std::fs::write(&path, doc.to_string()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rgx-home-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_game(dir: &Path) {
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        std::fs::write(dir.join("Game.ini"), "[Game]\nTitle=Test\n").unwrap();
    }

    #[test]
    fn finds_game_beside_then_inside_then_remembered() {
        let home = scratch("find");
        assert_eq!(find_game(&home), None);

        let elsewhere = scratch("find-elsewhere");
        make_game(&elsewhere);
        remember_game(&home, &elsewhere).unwrap();
        assert_eq!(find_game(&home), Some(elsewhere.clone()));

        make_game(&home);
        assert_eq!(find_game(&home), Some(home.clone()));

        make_game(&home.join("game"));
        assert_eq!(find_game(&home), Some(home.join("game")));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn remembering_keeps_other_settings() {
        let home = scratch("keep");
        std::fs::write(home.join(SETTINGS_FILE), "# mine\nfullscreen = true\n\n[keys]\nC = \"KeyZ\"\n").unwrap();
        let (first, second) = (home.join("bs"), home.join("bs2"));
        remember_game(&home, &first).unwrap();
        remember_game(&home, &second).unwrap();
        let text = std::fs::read_to_string(home.join(SETTINGS_FILE)).unwrap();
        assert!(text.contains("# mine") && text.contains("fullscreen = true") && text.contains("C = \"KeyZ\""));
        assert_eq!(text.matches("game_dir").count(), 1);
        assert_eq!(remembered_game(&home), Some(second));
        // game_dir must stay a top-level key, not land inside [keys].
        let doc = text.parse::<DocumentMut>().unwrap();
        assert!(doc["keys"].get("game_dir").is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}
