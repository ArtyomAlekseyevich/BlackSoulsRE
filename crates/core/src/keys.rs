//! Default keyboard layouts for the game's buttons, by physical key name
//! (winit's `KeyCode` spelling). The player builds its key table from these;
//! the headless runner uses them to turn scripted key presses into buttons.

/// Default keyboard bindings, per button: RPG Maker VX Ace's own layout.
/// Used as is with `wasd = false`.
pub const CLASSIC_KEYS: &[(&str, &[&str])] = &[
    ("DOWN", &["ArrowDown", "Numpad2"]),
    ("LEFT", &["ArrowLeft", "Numpad4"]),
    ("RIGHT", &["ArrowRight", "Numpad6"]),
    ("UP", &["ArrowUp", "Numpad8"]),
    ("A", &["ShiftLeft", "ShiftRight"]),
    ("B", &["Escape", "KeyX", "Numpad0", "Insert"]),
    ("C", &["Enter", "Space", "KeyZ"]),
    ("X", &["KeyA"]),
    ("Y", &["KeyS"]),
    ("Z", &["KeyD"]),
    ("L", &["KeyQ"]),
    ("R", &["KeyW"]),
    ("SHIFT", &["ShiftLeft", "ShiftRight"]),
    ("CTRL", &["ControlLeft", "ControlRight"]),
    ("ALT", &["AltLeft", "AltRight"]),
    ("F5", &["F5"]),
    ("F6", &["F6"]),
    ("F7", &["F7"]),
    ("F8", &["F8"]),
    ("F9", &["F9"]),
];

/// With `wasd = true` (the default): W A S D also walk, so the buttons the
/// classic layout put on A S D W move. The game's scripts use Z (switching
/// windows in item synthesis), L and R (page up / down in lists and battle
/// commands); X and Y are unused by its scripts and events but keep keys so
/// nothing is lost. Q stays L.
pub const WASD_KEYS: &[(&str, &[&str])] = &[
    ("DOWN", &["KeyS"]),
    ("LEFT", &["KeyA"]),
    ("RIGHT", &["KeyD"]),
    ("UP", &["KeyW"]),
];

/// Buttons whose classic keys WASD takes, and where they go instead.
pub const WASD_MOVED: &[(&str, &[&str])] = &[("X", &["KeyC"]), ("Y", &["KeyV"]), ("Z", &["KeyF"]), ("R", &["KeyE"])];

/// The default keys of every button for the chosen layout.
pub fn default_keys(wasd: bool) -> Vec<(&'static str, Vec<&'static str>)> {
    CLASSIC_KEYS
        .iter()
        .map(|(button, keys)| {
            let mut keys: Vec<&str> = match WASD_MOVED.iter().find(|(b, _)| wasd && b == button) {
                Some((_, moved)) => moved.to_vec(),
                None => keys.to_vec(),
            };
            if wasd {
                if let Some((_, extra)) = WASD_KEYS.iter().find(|(b, _)| b == button) {
                    keys.extend(extra.iter());
                }
            }
            (*button, keys)
        })
        .collect()
}

/// The buttons a key presses by default in the layout.
pub fn buttons_for_key(key: &str, wasd: bool) -> Vec<&'static str> {
    default_keys(wasd).into_iter().filter(|(_, keys)| keys.contains(&key)).map(|(b, _)| b).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_lookup() {
        assert_eq!(buttons_for_key("KeyW", true), ["UP"]);
        assert_eq!(buttons_for_key("KeyW", false), ["R"]);
        assert_eq!(buttons_for_key("ShiftLeft", true), ["A", "SHIFT"]);
        assert_eq!(buttons_for_key("KeyE", false), Vec::<&str>::new());
    }
}
