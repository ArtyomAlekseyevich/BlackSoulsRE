//! Gamepads through gilrs, read on the window thread once per redraw.

use crate::input::{PadButton, PadState};
use gilrs::{Axis, Button, EventType, Gilrs};

pub struct Gamepads {
    gilrs: Option<Gilrs>,
    states: Vec<PadState>,
}

const BUTTON_MAP: &[(Button, PadButton)] = &[
    (Button::South, PadButton::South),
    (Button::East, PadButton::East),
    (Button::West, PadButton::West),
    (Button::North, PadButton::North),
    (Button::LeftTrigger, PadButton::LeftShoulder),
    (Button::RightTrigger, PadButton::RightShoulder),
    (Button::Start, PadButton::Start),
    (Button::Select, PadButton::Select),
    (Button::DPadUp, PadButton::DPadUp),
    (Button::DPadDown, PadButton::DPadDown),
    (Button::DPadLeft, PadButton::DPadLeft),
    (Button::DPadRight, PadButton::DPadRight),
];

impl Gamepads {
    /// Starts gamepad support; without it the game runs on keyboard only.
    pub fn new() -> Gamepads {
        let gilrs = match Gilrs::new() {
            Ok(g) => Some(g),
            Err(gilrs::Error::NotImplemented(_)) => {
                eprintln!("gamepads: not supported on this platform; keyboard only");
                None
            }
            Err(e) => {
                eprintln!("gamepads: unavailable ({e}); keyboard only");
                None
            }
        };
        if let Some(g) = &gilrs {
            let names: Vec<String> = g.gamepads().map(|(_, pad)| pad.name().to_string()).collect();
            if names.is_empty() {
                eprintln!("gamepads: none connected (plug one in at any time)");
            } else {
                eprintln!("gamepads: {}", names.join(", "));
            }
        }
        Gamepads { gilrs, states: Vec::new() }
    }

    /// Takes pending events (connections come and go here) and reads every
    /// connected pad's current state.
    pub fn poll(&mut self) -> &[PadState] {
        self.states.clear();
        let Some(g) = &mut self.gilrs else { return &self.states };
        while let Some(ev) = g.next_event() {
            match ev.event {
                EventType::Connected => {
                    eprintln!("gamepad connected: {}", g.gamepad(ev.id).name());
                }
                EventType::Disconnected => {
                    eprintln!("gamepad disconnected: {}", g.gamepad(ev.id).name());
                }
                _ => {}
            }
        }
        // Reading levels rather than accumulating presses means a pad that
        // is unplugged, or a release missed while unfocused, cannot leave a
        // button stuck.
        for (_, pad) in g.gamepads() {
            let pressed = BUTTON_MAP.iter().filter(|(b, _)| pad.is_pressed(*b)).map(|(_, p)| *p).collect();
            self.states.push(PadState {
                pressed,
                stick: [pad.value(Axis::LeftStickX), pad.value(Axis::LeftStickY)],
                dpad_axis: [pad.value(Axis::DPadX), pad.value(Axis::DPadY)],
            });
        }
        &self.states
    }
}
