//! The mouse as the window thread sees it, collected between the logic
//! thread's reads.
//!
//! Positions arrive in physical window pixels (winit's cursor position, the
//! same units as the surface size, so window DPI needs no extra factor) and
//! are mapped onto the game's logical screen with the same placement the
//! renderer uses ([`rgx_core::screen::unfit`]), which covers letterbox,
//! integer and stretch scaling and the widened screen of widescreen mode.

use rgx_core::screen::{unfit, Fit};
use rgx_runtime::{mouse_button, Mouse};
use std::time::{Duration, Instant};
use winit::event::{MouseButton, MouseScrollDelta};

/// Pixels of a touchpad's smooth scrolling that count as one wheel notch.
const PIXELS_PER_NOTCH: f64 = 40.0;

/// The OS cursor hides after this long without the mouse moving.
pub const HIDE_AFTER: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub struct Tracker {
    /// Last cursor position in window pixels, while over the window.
    window_pos: Option<(f64, f64)>,
    logical: (f32, f32),
    inside: bool,
    held: u8,
    pressed: u8,
    /// Wheel notches not yet read; fractions stay for the next read.
    wheel: f64,
    moved: bool,
}

/// Where the game's screen sits: its logical size, the window's size and
/// the scaling mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub logical: (u32, u32),
    pub window: (u32, u32),
    pub mode: Fit,
}

pub fn button_bit(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => mouse_button::LEFT,
        MouseButton::Right => mouse_button::RIGHT,
        MouseButton::Middle => mouse_button::MIDDLE,
        MouseButton::Back => mouse_button::BACK,
        MouseButton::Forward => mouse_button::FORWARD,
        MouseButton::Other(_) => 0,
    }
}

/// Wheel notches in a scroll event; positive is up / away from the player.
pub fn notches(delta: MouseScrollDelta) -> f64 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y as f64,
        MouseScrollDelta::PixelDelta(p) => p.y / PIXELS_PER_NOTCH,
    }
}

impl Tracker {
    fn place(&mut self, layout: Layout) {
        match self.window_pos {
            Some(pos) => {
                let (p, inside) = unfit(layout.logical, layout.window, layout.mode, pos);
                self.logical = p;
                self.inside = inside;
            }
            None => self.inside = false,
        }
    }

    /// The cursor moved to `pos` (window pixels). Returns whether it really
    /// moved; some systems repeat the last position.
    pub fn moved_to(&mut self, pos: (f64, f64), layout: Layout) -> bool {
        let changed = self.window_pos != Some(pos);
        self.window_pos = Some(pos);
        self.place(layout);
        if changed {
            self.moved = true;
        }
        changed
    }

    /// The window was resized, the scaling mode changed or the game's
    /// screen changed size: the same window pixel is a different point.
    pub fn relayout(&mut self, layout: Layout) {
        self.place(layout);
    }

    pub fn left_window(&mut self) {
        self.window_pos = None;
        self.inside = false;
    }

    pub fn button(&mut self, bit: u8, down: bool) {
        if down {
            self.held |= bit;
            self.pressed |= bit;
        } else {
            self.held &= !bit;
        }
    }

    pub fn scroll(&mut self, notches: f64) {
        if notches.is_finite() {
            self.wheel = (self.wheel + notches).clamp(-100.0, 100.0);
        }
    }

    /// Focus went away: nothing stays held, and clicks not yet read are dropped.
    pub fn release_all(&mut self) {
        self.held = 0;
        self.pressed = 0;
        self.wheel = 0.0;
    }

    /// The state for the game, and a fresh start for what happens next.
    pub fn take(&mut self) -> Mouse {
        let whole = self.wheel.trunc();
        self.wheel -= whole;
        let m = Mouse {
            x: self.logical.0,
            y: self.logical.1,
            inside: self.inside,
            held: self.held,
            pressed: self.pressed,
            wheel: whole as i32,
            moved: self.moved,
        };
        self.pressed = 0;
        self.moved = false;
        m
    }
}

/// When the OS cursor shows: after the mouse moves, until it rests for
/// [`HIDE_AFTER`] or the keyboard or a gamepad is used.
#[derive(Debug)]
pub struct CursorShow {
    pub visible: bool,
    last_move: Instant,
}

impl CursorShow {
    pub fn new(now: Instant) -> CursorShow {
        CursorShow { visible: true, last_move: now }
    }

    /// The mouse moved: show it. Returns the visibility to set, if it changes.
    pub fn mouse_moved(&mut self, now: Instant) -> Option<bool> {
        self.last_move = now;
        self.set(true)
    }

    /// A key or gamepad button was used.
    pub fn other_input(&mut self) -> Option<bool> {
        self.set(false)
    }

    pub fn tick(&mut self, now: Instant) -> Option<bool> {
        if self.visible && now.duration_since(self.last_move) >= HIDE_AFTER {
            return self.set(false);
        }
        None
    }

    fn set(&mut self, visible: bool) -> Option<bool> {
        (self.visible != visible).then(|| {
            self.visible = visible;
            visible
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: Layout = Layout { logical: (544, 416), window: (1088, 832), mode: Fit::Integer };

    #[test]
    fn positions_map_to_the_logical_screen() {
        let mut t = Tracker::default();
        assert!(t.moved_to((200.0, 100.0), LAYOUT));
        let m = t.take();
        assert!(m.inside && m.moved);
        assert_eq!((m.x, m.y), (100.0, 50.0));
        assert!(!t.take().moved, "moved is reported once");
        assert!(!t.moved_to((200.0, 100.0), LAYOUT), "same spot again is not a move");
        assert!(!t.take().moved);
    }

    #[test]
    fn relayout_keeps_the_window_pixel() {
        let mut t = Tracker::default();
        t.moved_to((544.0, 416.0), LAYOUT);
        t.take();
        // The game's screen widened to 740 wide in a 1480x832 window.
        t.relayout(Layout { logical: (740, 416), window: (1480, 832), mode: Fit::Integer });
        let m = t.take();
        assert_eq!((m.x, m.y), (272.0, 208.0));
        assert!(!m.moved, "the cursor itself did not move");
    }

    #[test]
    fn leaving_the_window_is_not_inside() {
        let mut t = Tracker::default();
        t.moved_to((10.0, 10.0), LAYOUT);
        t.left_window();
        assert!(!t.take().inside);
        // On a letterbox bar: outside the game's screen.
        let wide = Layout { logical: (544, 416), window: (2000, 832), mode: Fit::Integer };
        t.moved_to((5.0, 400.0), wide);
        assert!(!t.take().inside);
    }

    #[test]
    fn quick_clicks_are_not_lost() {
        let mut t = Tracker::default();
        t.button(mouse_button::LEFT, true);
        t.button(mouse_button::LEFT, false);
        let m = t.take();
        assert_eq!((m.held, m.pressed), (0, mouse_button::LEFT));
        assert_eq!(t.take().pressed, 0);
        t.button(mouse_button::RIGHT, true);
        let m = t.take();
        assert_eq!((m.held, m.pressed), (mouse_button::RIGHT, mouse_button::RIGHT));
        let m = t.take();
        assert_eq!((m.held, m.pressed), (mouse_button::RIGHT, 0), "held, but no new press");
        t.release_all();
        assert_eq!(t.take().held, 0);
    }

    #[test]
    fn wheel_keeps_fractions() {
        let mut t = Tracker::default();
        t.scroll(0.6);
        assert_eq!(t.take().wheel, 0);
        t.scroll(0.6);
        assert_eq!(t.take().wheel, 1);
        t.scroll(-3.0);
        assert_eq!(t.take().wheel, -2, "0.2 left over, then -3");
        t.scroll(f64::NAN);
        assert_eq!(t.take().wheel, 0);
        assert_eq!(notches(MouseScrollDelta::LineDelta(0.0, -1.0)), -1.0);
    }

    #[test]
    fn cursor_hides_when_idle_or_on_keys() {
        let t0 = Instant::now();
        let mut c = CursorShow::new(t0);
        assert_eq!(c.tick(t0 + Duration::from_secs(1)), None);
        assert_eq!(c.tick(t0 + HIDE_AFTER), Some(false));
        assert_eq!(c.tick(t0 + HIDE_AFTER * 2), None, "already hidden");
        assert_eq!(c.mouse_moved(t0 + HIDE_AFTER * 2), Some(true));
        assert_eq!(c.mouse_moved(t0 + HIDE_AFTER * 2), None);
        assert_eq!(c.other_input(), Some(false));
        assert_eq!(c.other_input(), None);
    }
}
