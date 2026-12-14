//! Game buttons: which keyboard keys and gamepad controls press them.
//!
//! The game sees a bitmask with one bit per name in [`BUTTONS`]. Keyboard
//! keys map to buttons through a [`KeyTable`] built from defaults plus the
//! `[keys]` settings; gamepads map through [`pad_bits`].

use std::collections::HashMap;
use winit::keyboard::KeyCode;

/// Button names in bit order; the same list the scripts' Input module uses.
pub const BUTTONS: [&str; 20] = [
    "DOWN", "LEFT", "RIGHT", "UP", "A", "B", "C", "X", "Y", "Z", "L", "R", "SHIFT", "CTRL", "ALT",
    "F5", "F6", "F7", "F8", "F9",
];

pub fn bit(button: &str) -> u32 {
    BUTTONS.iter().position(|b| *b == button).map_or(0, |i| 1 << i)
}

pub use rgx_core::keys::{default_keys, WASD_KEYS};

/// Engine keys, handled before the game's bindings.
pub const HOTKEYS: &[(&str, &str)] = &[
    ("F1", "print key bindings and settings"),
    ("F2", "frame rates in the window title"),
    ("F3", "testing kit on the map: teleport, walk through walls, toggles"),
    ("F4", "motion interpolation on/off"),
    ("F10", "scaling mode (letterbox, integer, stretch)"),
    ("F11 / Alt+Enter", "fullscreen"),
    ("F12", "restart the game"),
];

/// Mouse controls, for the help text.
pub const MOUSE_HELP: &[(&str, &str)] = &[
    ("move", "point at a menu item to select it"),
    ("left click", "confirm the item clicked / advance a message / walk to the tile (or talk to what is there)"),
    ("right click", "cancel / back; on the map, open the menu"),
    ("wheel", "scroll lists, change a number"),
    ("back button", "same as right click"),
];

/// Gamepad bindings, for the help text.
pub const PAD_HELP: &str = "D-pad / left stick = directions, A (south) = C, B (east) = B, \
X (west) = A, Y (north) = X, LB = L, RB = R, Start = B, Select = Y";

macro_rules! key_names {
    ($($k:ident)*) => {
        /// Parses a winit `KeyCode` name such as `"KeyZ"` or `"ArrowUp"`.
        pub fn key_from_name(name: &str) -> Option<KeyCode> {
            match name {
                $(stringify!($k) => Some(KeyCode::$k),)*
                _ => None,
            }
        }
    };
}

key_names! {
    Backquote Backslash BracketLeft BracketRight Comma Digit0 Digit1 Digit2 Digit3 Digit4
    Digit5 Digit6 Digit7 Digit8 Digit9 Equal IntlBackslash IntlRo IntlYen KeyA KeyB KeyC KeyD
    KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV
    KeyW KeyX KeyY KeyZ Minus Period Quote Semicolon Slash AltLeft AltRight Backspace CapsLock
    ContextMenu ControlLeft ControlRight Enter SuperLeft SuperRight ShiftLeft ShiftRight Space
    Tab Convert KanaMode NonConvert Delete End Home Insert PageDown PageUp ArrowDown ArrowLeft
    ArrowRight ArrowUp NumLock Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7
    Numpad8 Numpad9 NumpadAdd NumpadComma NumpadDecimal NumpadDivide NumpadEnter NumpadEqual
    NumpadMultiply NumpadSubtract Escape PrintScreen ScrollLock Pause F1 F2 F3 F4 F5 F6 F7 F8
    F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24
}

/// Which buttons each key presses.
#[derive(Debug, Clone, Default)]
pub struct KeyTable {
    map: HashMap<KeyCode, u32>,
}

impl KeyTable {
    /// Defaults for the layout (`wasd` or the classic one), with each button
    /// named in `overrides` rebound to exactly the keys given. A key the
    /// player binds stops walking through WASD, so an old habit such as
    /// `X = "KeyA"` gets exactly what it asks for. Returns one warning per
    /// unknown button or key name.
    pub fn build(overrides: &[(String, Vec<String>)], wasd: bool) -> (KeyTable, Vec<String>) {
        let mut warnings = Vec::new();
        let mut per_button: Vec<(&str, Vec<KeyCode>)> = default_keys(wasd)
            .into_iter()
            .map(|(b, keys)| (b, keys.iter().filter_map(|k| key_from_name(k)).collect()))
            .collect();
        let wasd_codes: Vec<(&str, KeyCode)> = WASD_KEYS
            .iter()
            .filter(|_| wasd)
            .flat_map(|(b, keys)| keys.iter().filter_map(|k| Some((*b, key_from_name(k)?))))
            .collect();
        for (button, names) in overrides {
            let upper = button.to_ascii_uppercase();
            let Some(slot) = per_button.iter_mut().find(|(b, _)| *b == upper) else {
                warnings.push(format!("[keys] unknown button `{button}` ignored"));
                continue;
            };
            slot.1.clear();
            let mut bound = Vec::new();
            for name in names {
                match key_from_name(name.trim()) {
                    Some(code) => bound.push(code),
                    None => warnings.push(format!("[keys] {button}: unknown key name `{name}` ignored")),
                }
            }
            slot.1.extend(bound.iter().copied());
            for code in bound {
                for (dir, wasd_code) in &wasd_codes {
                    if *wasd_code == code && *dir != upper {
                        if let Some((_, keys)) = per_button.iter_mut().find(|(b, _)| b == dir) {
                            keys.retain(|k| *k != code);
                        }
                    }
                }
            }
        }
        let mut map: HashMap<KeyCode, u32> = HashMap::new();
        for (button, keys) in &per_button {
            for key in keys {
                *map.entry(*key).or_default() |= bit(button);
            }
        }
        (KeyTable { map }, warnings)
    }

    pub fn bits(&self, key: KeyCode) -> u32 {
        self.map.get(&key).copied().unwrap_or(0)
    }

    /// The buttons pressed by a set of held keys.
    pub fn held_bits<'a>(&self, held: impl IntoIterator<Item = &'a KeyCode>) -> u32 {
        held.into_iter().fold(0, |bits, key| bits | self.bits(*key))
    }

    /// One line per button: `C: KeyZ, Enter, Space`.
    pub fn describe(&self) -> Vec<String> {
        BUTTONS
            .iter()
            .map(|button| {
                let mut keys: Vec<String> = self
                    .map
                    .iter()
                    .filter(|(_, bits)| *bits & bit(button) != 0)
                    .map(|(k, _)| format!("{k:?}"))
                    .collect();
                keys.sort();
                let keys = if keys.is_empty() { "(none)".to_string() } else { keys.join(", ") };
                format!("{button:>5}: {keys}")
            })
            .collect()
    }
}

/// Gamepad controls the game uses, independent of the gamepad library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    LeftShoulder,
    RightShoulder,
    Start,
    Select,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

/// One gamepad's state this frame. Stick and d-pad axes run -1..1 with
/// positive y pointing up.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PadState {
    pub pressed: Vec<PadButton>,
    pub stick: [f32; 2],
    pub dpad_axis: [f32; 2],
}

/// How far the left stick has to move before it counts.
pub const STICK_DEAD_ZONE: f32 = 0.35;

/// Directions a stick position presses: (down, left, right, up). Inside the
/// dead zone nothing is pressed; outside it the stick works in eight
/// sectors, so a mostly-horizontal push does not also press up or down.
pub fn stick_dirs(x: f32, y: f32, dead_zone: f32) -> [bool; 4] {
    let len = (x * x + y * y).sqrt();
    if !len.is_finite() || len < dead_zone {
        return [false; 4];
    }
    // sin(22.5°): a component counts when it is within 67.5° of its axis.
    let edge = len * 0.382_683_43;
    [y < -edge, x < -edge, x > edge, y > edge]
}

fn pad_button_bits(b: PadButton) -> u32 {
    match b {
        PadButton::South => bit("C"),
        PadButton::East => bit("B"),
        PadButton::West => bit("A"),
        PadButton::North => bit("X"),
        PadButton::LeftShoulder => bit("L"),
        PadButton::RightShoulder => bit("R"),
        PadButton::Start => bit("B"),
        PadButton::Select => bit("Y"),
        PadButton::DPadUp => bit("UP"),
        PadButton::DPadDown => bit("DOWN"),
        PadButton::DPadLeft => bit("LEFT"),
        PadButton::DPadRight => bit("RIGHT"),
    }
}

fn dir_bits(dirs: [bool; 4]) -> u32 {
    ["DOWN", "LEFT", "RIGHT", "UP"]
        .iter()
        .zip(dirs)
        .filter(|(_, on)| *on)
        .fold(0, |bits, (name, _)| bits | bit(name))
}

/// The buttons one gamepad presses.
pub fn pad_bits(pad: &PadState) -> u32 {
    let mut bits = pad.pressed.iter().fold(0, |bits, b| bits | pad_button_bits(*b));
    bits |= dir_bits(stick_dirs(pad.stick[0], pad.stick[1], STICK_DEAD_ZONE));
    // Some pads report the d-pad as a hat axis rather than buttons.
    bits |= dir_bits(stick_dirs(pad.dpad_axis[0], pad.dpad_axis[1], 0.5));
    bits
}

/// The game's view of all input: keyboard and every gamepad merged.
pub fn merged_bits(keyboard: u32, pads: &[PadState]) -> u32 {
    pads.iter().fold(keyboard, |bits, pad| bits | pad_bits(pad))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(bits: u32) -> Vec<&'static str> {
        BUTTONS.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, b)| *b).collect()
    }

    #[test]
    fn button_order_is_fixed() {
        assert_eq!(BUTTONS[0], "DOWN");
        assert_eq!(BUTTONS[6], "C");
        assert_eq!(BUTTONS[19], "F9");
        assert_eq!(bit("C"), 1 << 6);
        assert_eq!(bit("nope"), 0);
    }

    #[test]
    fn key_names_parse() {
        assert_eq!(key_from_name("KeyZ"), Some(KeyCode::KeyZ));
        assert_eq!(key_from_name("ArrowUp"), Some(KeyCode::ArrowUp));
        assert_eq!(key_from_name("Numpad0"), Some(KeyCode::Numpad0));
        assert_eq!(key_from_name("F12"), Some(KeyCode::F12));
        assert_eq!(key_from_name("keyz"), None);
        assert_eq!(key_from_name("Z"), None);
        // Every default names a real key.
        for wasd in [false, true] {
            for (_, keys) in default_keys(wasd) {
                for k in keys {
                    assert!(key_from_name(k).is_some(), "{k}");
                }
            }
        }
        // Names round-trip through winit's own spelling.
        assert_eq!(format!("{:?}", KeyCode::ShiftLeft), "ShiftLeft");
    }

    #[test]
    fn wasd_layout() {
        let (t, warnings) = KeyTable::build(&[], true);
        assert!(warnings.is_empty());
        assert_eq!(names(t.bits(KeyCode::KeyW)), ["UP"]);
        assert_eq!(names(t.bits(KeyCode::KeyA)), ["LEFT"]);
        assert_eq!(names(t.bits(KeyCode::KeyS)), ["DOWN"]);
        assert_eq!(names(t.bits(KeyCode::KeyD)), ["RIGHT"]);
        assert_eq!(names(t.bits(KeyCode::ArrowUp)), ["UP"], "arrows still walk");
        assert_eq!(names(t.bits(KeyCode::KeyQ)), ["L"]);
        assert_eq!(names(t.bits(KeyCode::KeyE)), ["R"]);
        assert_eq!(names(t.bits(KeyCode::KeyF)), ["Z"]);
        assert_eq!(names(t.bits(KeyCode::KeyC)), ["X"]);
        assert_eq!(names(t.bits(KeyCode::KeyV)), ["Y"]);
        assert_eq!(names(t.bits(KeyCode::KeyZ)), ["C"]);
        assert_eq!(names(t.bits(KeyCode::KeyX)), ["B"]);
        assert_eq!(names(t.bits(KeyCode::ShiftLeft)), ["A", "SHIFT"], "dash");
    }

    #[test]
    fn no_default_key_presses_two_buttons() {
        for wasd in [false, true] {
            let (t, _) = KeyTable::build(&[], wasd);
            for (key, bits) in &t.map {
                let n = bits.count_ones();
                // Shift is both the game's A (dash) and SHIFT, as in the original.
                let shift = matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight);
                assert!(n == 1 || (shift && n == 2), "{key:?} presses {:?} (wasd {wasd})", names(*bits));
            }
            // Every button the game reads keeps at least one key.
            for b in BUTTONS {
                assert!(t.map.values().any(|bits| bits & bit(b) != 0), "{b} has no key (wasd {wasd})");
            }
        }
    }

    #[test]
    fn player_bindings_win_over_wasd() {
        // An old habit: X on A. A then no longer walks left.
        let overrides = vec![("X".to_string(), vec!["KeyA".to_string()])];
        let (t, _) = KeyTable::build(&overrides, true);
        assert_eq!(names(t.bits(KeyCode::KeyA)), ["X"]);
        assert_eq!(t.bits(KeyCode::KeyC), 0, "X has only the key it was given");
        assert_eq!(names(t.bits(KeyCode::KeyD)), ["RIGHT"], "the rest of WASD stays");
        // Rebinding a direction replaces its keys, WASD included.
        let overrides = vec![("UP".to_string(), vec!["KeyI".to_string()])];
        let (t, _) = KeyTable::build(&overrides, true);
        assert_eq!(t.bits(KeyCode::KeyW), 0);
        assert_eq!(t.bits(KeyCode::ArrowUp), 0);
        assert_eq!(names(t.bits(KeyCode::KeyI)), ["UP"]);
        // A direction may also be bound to its own WASD key explicitly.
        let overrides = vec![("LEFT".to_string(), vec!["KeyA".to_string(), "ArrowLeft".to_string()])];
        let (t, _) = KeyTable::build(&overrides, true);
        assert_eq!(names(t.bits(KeyCode::KeyA)), ["LEFT"]);
    }

    #[test]
    fn default_table_matches_the_old_bindings() {
        let (t, warnings) = KeyTable::build(&[], false);
        assert!(warnings.is_empty());
        assert_eq!(names(t.bits(KeyCode::ShiftLeft)), ["A", "SHIFT"]);
        assert_eq!(names(t.bits(KeyCode::KeyZ)), ["C"]);
        assert_eq!(names(t.bits(KeyCode::Escape)), ["B"]);
        assert_eq!(names(t.bits(KeyCode::Numpad8)), ["UP"]);
        assert_eq!(t.bits(KeyCode::KeyP), 0);
    }

    #[test]
    fn overrides_replace_a_buttons_keys() {
        let overrides = vec![
            ("C".to_string(), vec!["KeyJ".to_string(), "Enter".to_string()]),
            ("b".to_string(), vec!["KeyK".to_string(), "Bogus".to_string()]),
            ("JUMP".to_string(), vec!["Space".to_string()]),
        ];
        let (t, warnings) = KeyTable::build(&overrides, false);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("Bogus")));
        assert!(warnings.iter().any(|w| w.contains("JUMP")));
        assert_eq!(names(t.bits(KeyCode::KeyJ)), ["C"]);
        assert_eq!(t.bits(KeyCode::KeyZ), 0, "Z no longer confirms");
        assert_eq!(t.bits(KeyCode::Space), 0);
        assert_eq!(names(t.bits(KeyCode::KeyK)), ["B"]);
        assert_eq!(t.bits(KeyCode::Escape), 0);
        // Other buttons keep their defaults.
        assert_eq!(names(t.bits(KeyCode::KeyA)), ["X"]);
    }

    #[test]
    fn one_key_can_press_several_buttons() {
        let overrides = vec![("L".to_string(), vec!["KeyZ".to_string()])];
        let (t, _) = KeyTable::build(&overrides, false);
        assert_eq!(names(t.bits(KeyCode::KeyZ)), ["C", "L"]);
    }

    #[test]
    fn held_keys_combine() {
        let (t, _) = KeyTable::build(&[], false);
        let held = [KeyCode::ArrowLeft, KeyCode::KeyX, KeyCode::KeyP];
        assert_eq!(names(t.held_bits(held.iter())), ["LEFT", "B"]);
    }

    #[test]
    fn stick_dead_zone_and_sectors() {
        assert_eq!(stick_dirs(0.0, 0.0, 0.35), [false; 4]);
        assert_eq!(stick_dirs(0.2, -0.2, 0.35), [false; 4], "small drift is ignored");
        assert_eq!(stick_dirs(0.9, 0.1, 0.35), [false, false, true, false]);
        assert_eq!(stick_dirs(-0.1, -0.8, 0.35), [true, false, false, false]);
        assert_eq!(stick_dirs(0.0, 1.0, 0.35), [false, false, false, true]);
        assert_eq!(stick_dirs(0.6, 0.6, 0.35), [false, false, true, true], "diagonal");
        assert_eq!(stick_dirs(-0.5, -0.5, 0.35), [true, true, false, false]);
        assert_eq!(stick_dirs(f32::NAN, 0.0, 0.35), [false; 4]);
    }

    #[test]
    fn gamepad_mapping() {
        let pad = PadState {
            pressed: vec![PadButton::South, PadButton::LeftShoulder, PadButton::Select],
            stick: [0.0, 0.0],
            dpad_axis: [0.0, 0.0],
        };
        assert_eq!(names(pad_bits(&pad)), ["C", "Y", "L"]);
        let pad = PadState {
            pressed: vec![PadButton::Start, PadButton::West, PadButton::North, PadButton::DPadDown],
            ..Default::default()
        };
        assert_eq!(names(pad_bits(&pad)), ["DOWN", "A", "B", "X"]);
        let pad = PadState { stick: [-0.9, 0.0], dpad_axis: [0.0, 1.0], ..Default::default() };
        assert_eq!(names(pad_bits(&pad)), ["LEFT", "UP"]);
    }

    #[test]
    fn keyboard_and_pads_merge() {
        let (t, _) = KeyTable::build(&[], false);
        let kb = t.held_bits([KeyCode::ShiftLeft].iter());
        let pads = [
            PadState { pressed: vec![PadButton::East], ..Default::default() },
            PadState { stick: [0.0, -1.0], ..Default::default() },
        ];
        assert_eq!(names(merged_bits(kb, &pads)), ["DOWN", "A", "B", "SHIFT"]);
        assert_eq!(merged_bits(0, &[]), 0);
    }
}
