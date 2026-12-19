//! Which mods load: every folder in `mods/`, in name order, except the ones
//! listed in `rgx.toml` as `disabled_mods = ["name", ...]`. A switched-off
//! mod stays where it is; turning it back on is taking its name out of the
//! list (the launcher's Mods panel does both).

use crate::home::SETTINGS_FILE;
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, Value};

/// The setting holding the switched-off mods.
pub const KEY: &str = "disabled_mods";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
    /// The folder's name, as written in `disabled_mods`.
    pub name: String,
    pub dir: PathBuf,
    pub enabled: bool,
}

/// The settings file that goes with `mods_dir` (they sit side by side).
pub fn settings_file(mods_dir: &Path) -> PathBuf {
    mods_dir.parent().unwrap_or(Path::new("")).join(SETTINGS_FILE)
}

/// The names listed in `disabled_mods` in the settings file beside
/// `mods_dir`. A missing or unreadable file switches nothing off.
pub fn disabled(mods_dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(settings_file(mods_dir)) else { return Vec::new() };
    let Ok(doc) = text.parse::<DocumentMut>() else { return Vec::new() };
    doc.get(KEY)
        .and_then(Item::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Every mod folder, on or off, in load order.
pub fn list(mods_dir: &Path) -> Vec<Mod> {
    let off = disabled(mods_dir);
    let Ok(rd) = std::fs::read_dir(mods_dir) else { return Vec::new() };
    let mut mods: Vec<Mod> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .map(|dir| {
            let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let enabled = !off.contains(&name);
            Mod { name, dir, enabled }
        })
        .collect();
    mods.sort_by(|a, b| a.dir.cmp(&b.dir));
    mods
}

/// The mods that load, in load order.
pub fn active(mods_dir: &Path) -> Vec<Mod> {
    list(mods_dir).into_iter().filter(|m| m.enabled).collect()
}

/// Switches a mod on or off in the settings file beside `mods_dir`,
/// keeping everything else in it (comments included).
pub fn set_enabled(mods_dir: &Path, name: &str, enabled: bool) -> Result<(), String> {
    let path = settings_file(mods_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc = text.parse::<DocumentMut>().map_err(|_| format!("{SETTINGS_FILE} is not valid TOML"))?;
    let mut names: Vec<String> = doc
        .get(KEY)
        .and_then(Item::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    names.retain(|n| n != name);
    if !enabled {
        names.push(name.to_string());
        names.sort();
    }
    let mut array = Array::new();
    for n in &names {
        array.push(n.as_str());
    }
    match doc.get_mut(KEY).and_then(Item::as_value_mut) {
        Some(slot) => {
            let decor = slot.decor().clone();
            *slot = Value::Array(array);
            *slot.decor_mut() = decor;
        }
        None => {
            doc[KEY] = toml_edit::value(array);
            if let Some(mut key) = doc.key_mut(KEY) {
                key.leaf_decor_mut()
                    .set_prefix("\n# Mods in mods/ that are switched off (the launcher's Mods panel sets this).\n");
            }
        }
    }
    std::fs::write(&path, doc.to_string()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rgx-mods-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        dir
    }

    #[test]
    fn toggles_keep_the_rest_of_the_file() {
        let home = scratch("toggle");
        let mods = home.join("mods");
        for n in ["b", "a", "c"] {
            std::fs::create_dir_all(mods.join(n)).unwrap();
        }
        std::fs::write(mods.join("not-a-folder.txt"), "").unwrap();
        std::fs::write(home.join(SETTINGS_FILE), "# mine\nfullscreen = true # yes\n").unwrap();

        let names = |v: Vec<Mod>| v.into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(active(&mods)), ["a", "b", "c"]);

        set_enabled(&mods, "c", false).unwrap();
        set_enabled(&mods, "a", false).unwrap();
        assert_eq!(names(active(&mods)), ["b"]);
        assert_eq!(disabled(&mods), ["a", "c"]);
        assert_eq!(list(&mods).len(), 3);

        set_enabled(&mods, "a", true).unwrap();
        assert_eq!(names(active(&mods)), ["a", "b"]);

        let text = std::fs::read_to_string(home.join(SETTINGS_FILE)).unwrap();
        assert!(text.starts_with("# mine\nfullscreen = true # yes\n"), "{text}");
        assert!(text.contains("disabled_mods = [\"c\"]"), "{text}");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn no_settings_file_means_everything_loads() {
        let home = scratch("none");
        let mods = home.join("mods");
        std::fs::create_dir_all(mods.join("x")).unwrap();
        assert_eq!(active(&mods).len(), 1);
        let _ = std::fs::remove_dir_all(&home);
    }
}
