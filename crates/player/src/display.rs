//! Window sizing, present mode and title decisions, as plain functions.

use crate::settings::{fit_name, TextScale};
use rgx_core::screen::Fit;

/// Logical height assumed for `text_scale = auto`, since the game's real
/// size is only known once its scripts run.
pub const AUTO_SCALE_HEIGHT: u32 = 480;
pub const MAX_TEXT_SCALE: u32 = 4;

/// The detail level for script-drawn bitmaps: the largest n with
/// `AUTO_SCALE_HEIGHT * n <= window_height`, between 1 and 4.
pub fn text_scale(setting: TextScale, window_height: u32) -> u32 {
    match setting {
        TextScale::Fixed(n) => n.clamp(1, MAX_TEXT_SCALE),
        TextScale::Auto => (window_height / AUTO_SCALE_HEIGHT).clamp(1, MAX_TEXT_SCALE),
    }
}

/// The base size the default window is a multiple of.
pub const BASE_SIZE: (u32, u32) = (640, 480);

/// The largest whole multiple of 640x480 that fits in `area` (the
/// monitor, minus room for panels and the title bar), at least 1x.
pub fn initial_window_size(monitor: Option<(u32, u32)>) -> (u32, u32) {
    let n = match monitor {
        Some((w, h)) if w > 0 && h > 0 => {
            // Leave a tenth of the height for task bars and decorations.
            let usable_h = h - h / 10;
            (w / BASE_SIZE.0).min(usable_h / BASE_SIZE.1).max(1)
        }
        _ => 2,
    };
    (BASE_SIZE.0 * n, BASE_SIZE.1 * n)
}

/// Present modes in order of preference.
pub fn choose_present_mode(vsync: bool, supported: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    use wgpu::PresentMode::*;
    let wanted: &[wgpu::PresentMode] = if vsync { &[Fifo, FifoRelaxed] } else { &[Immediate, Mailbox, Fifo] };
    wanted
        .iter()
        .copied()
        .find(|m| supported.contains(m))
        // Fifo is required to be supported everywhere; Auto lets wgpu pick.
        .unwrap_or(if vsync { AutoVsync } else { AutoNoVsync })
}

/// The window title, with frame rates when the readout is on.
pub fn window_title(game: &str, readout: Option<(f32, f32)>, interpolation: bool, mode: Fit) -> String {
    match readout {
        None => game.to_string(),
        Some((fps, logic)) => format!(
            "{game} | {fps:.0} fps | logic {logic:.0} | interpolation {} | {}",
            if interpolation { "on" } else { "off" },
            fit_name(mode)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_text_scale() {
        assert_eq!(text_scale(TextScale::Auto, 0), 1);
        assert_eq!(text_scale(TextScale::Auto, 479), 1);
        assert_eq!(text_scale(TextScale::Auto, 960), 2);
        assert_eq!(text_scale(TextScale::Auto, 1080), 2);
        assert_eq!(text_scale(TextScale::Auto, 1440), 3);
        assert_eq!(text_scale(TextScale::Auto, 4320), 4, "capped");
        assert_eq!(text_scale(TextScale::Fixed(3), 100), 3);
        assert_eq!(text_scale(TextScale::Fixed(9), 100), 4);
    }

    #[test]
    fn window_size_from_monitor() {
        assert_eq!(initial_window_size(Some((1920, 1080))), (1280, 960));
        assert_eq!(initial_window_size(Some((2560, 1440))), (1280, 960), "3x would cover the task bar");
        assert_eq!(initial_window_size(Some((2560, 1600))), (1920, 1440));
        assert_eq!(initial_window_size(Some((3840, 2160))), (2560, 1920));
        assert_eq!(initial_window_size(Some((1366, 768))), (640, 480));
        assert_eq!(initial_window_size(Some((800, 400))), (640, 480), "at least 1x");
        assert_eq!(initial_window_size(None), (1280, 960));
    }

    #[test]
    fn present_modes() {
        use wgpu::PresentMode::*;
        assert_eq!(choose_present_mode(true, &[Fifo, Immediate]), Fifo);
        assert_eq!(choose_present_mode(true, &[FifoRelaxed, Fifo]), Fifo);
        assert_eq!(choose_present_mode(true, &[FifoRelaxed]), FifoRelaxed);
        assert_eq!(choose_present_mode(false, &[Fifo, Mailbox, Immediate]), Immediate);
        assert_eq!(choose_present_mode(false, &[Fifo, Mailbox]), Mailbox);
        assert_eq!(choose_present_mode(false, &[Fifo]), Fifo, "vsync off falls back to vsync");
        assert_eq!(choose_present_mode(true, &[]), AutoVsync);
    }

    #[test]
    fn titles() {
        assert_eq!(window_title("Game", None, true, Fit::Letterbox), "Game");
        assert_eq!(
            window_title("Game", Some((143.6, 60.0)), true, Fit::Integer),
            "Game | 144 fps | logic 60 | interpolation on | integer"
        );
        assert_eq!(
            window_title("Game", Some((60.0, 59.9)), false, Fit::Stretch),
            "Game | 60 fps | logic 60 | interpolation off | stretch"
        );
    }
}
