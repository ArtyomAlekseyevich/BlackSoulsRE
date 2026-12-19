//! Runs a game with no window, for testing how far its scripts get.
//!
//! Usage: rgx-run <game-dir> [--frames N] [--press BUTTON@FRAME[+HOLD]]...
//!                [--shot FRAME=FILE.png]... [--autoplay FROM[-TO]] [--check-data] [--scale N] [--wide W:H]
//!                [--mouse X,Y@FRAME]... [--click BUTTON[:X,Y]@FRAME[+HOLD]]... [--wheel N@FRAME]...
//!
//! `--autoplay 2000` presses down then confirm every 90 frames from frame 2000
//! (`2000-7000` stops again at 7000), which is enough to get through dialogue and choices unattended.
//! `--press C@120` holds the confirm button on frame 120; `+30` holds it for
//! 30 frames. `--shot 300=title.png` saves what frame 300 looks like.
//! `--press key:F3@300` holds a raw keyboard key (winit names: `KeyA`,
//! `Digit1`, `Backspace`) for engine tools that read keys, such as the F3 testing kit,
//! and also the game buttons that key presses in the player's default layout
//! (`key:KeyW` walks up; `--classic-keys` uses RPG Maker's layout instead).
//! Mouse input for testing menus and click-to-move, in logical screen pixels:
//! `--mouse 120,80@300` puts the cursor there on frame 300 (a move);
//! `--click left@310` presses a button (`left`, `right`, `middle`, `back`,
//! `forward`) on frame 310, `left@310+20` holds it, and `left:120,80@310`
//! moves there first; `--wheel -2@320` turns the wheel two notches down.
//! `--scale 2` keeps script-drawn bitmaps at twice the detail and saves
//! screenshots at twice the game's resolution.

use rgx_gfx::{Frame, Renderer};
use rgx_runtime::{mouse_button, Config, Host, Mouse};
use std::path::PathBuf;

struct Press {
    button: String,
    from: u64,
    frames: u64,
}

/// Scripted mouse input, by frame.
#[derive(Default)]
struct MouseScript {
    moves: Vec<(u64, f32, f32)>,
    /// Button bit, first frame, frames held.
    clicks: Vec<(u8, u64, u64)>,
    wheel: Vec<(u64, i32)>,
    /// The frame of the last read; events after it are new.
    read_at: Option<u64>,
}

impl MouseScript {
    fn is_empty(&self) -> bool {
        self.moves.is_empty() && self.clicks.is_empty() && self.wheel.is_empty()
    }

    /// The state on frame `now`, with everything since the previous read.
    fn read(&mut self, now: u64) -> Mouse {
        let new = |at: u64, read_at: Option<u64>| at <= now && read_at.is_none_or(|r| at > r);
        let r = self.read_at;
        let pos = self.moves.iter().filter(|(at, ..)| *at <= now).max_by_key(|(at, ..)| *at);
        let m = Mouse {
            x: pos.map_or(0.0, |p| p.1),
            y: pos.map_or(0.0, |p| p.2),
            inside: pos.is_some(),
            held: self.clicks.iter().filter(|(_, at, n)| now >= *at && now < at + n).fold(0, |b, c| b | c.0),
            pressed: self.clicks.iter().filter(|(_, at, _)| new(*at, r)).fold(0, |b, c| b | c.0),
            wheel: self.wheel.iter().filter(|(at, _)| new(*at, r)).map(|w| w.1).sum(),
            moved: self.moves.iter().any(|(at, ..)| new(*at, r)),
        };
        self.read_at = Some(now);
        m
    }
}

fn parse_xy(spec: &str) -> Option<(f32, f32)> {
    let (x, y) = spec.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// `X,Y@FRAME`
fn parse_mouse(spec: &str) -> Option<(u64, f32, f32)> {
    let (xy, at) = spec.split_once('@')?;
    let (x, y) = parse_xy(xy)?;
    Some((at.parse().ok()?, x, y))
}

/// `BUTTON[:X,Y]@FRAME[+HOLD]`: the click, and the move it starts with.
fn parse_click(spec: &str) -> Option<((u8, u64, u64), Option<(u64, f32, f32)>)> {
    let (what, when) = spec.split_once('@')?;
    let (name, xy) = match what.split_once(':') {
        Some((name, xy)) => (name, Some(parse_xy(xy)?)),
        None => (what, None),
    };
    let bit = match name.to_ascii_lowercase().as_str() {
        "left" => mouse_button::LEFT,
        "right" => mouse_button::RIGHT,
        "middle" => mouse_button::MIDDLE,
        "back" => mouse_button::BACK,
        "forward" => mouse_button::FORWARD,
        _ => return None,
    };
    let (from, hold) = match when.split_once('+') {
        Some((from, hold)) => (from.parse().ok()?, hold.parse().ok()?),
        None => (when.parse().ok()?, 1),
    };
    Some(((bit, from, hold), xy.map(|(x, y)| (from, x, y))))
}

/// `NOTCHES@FRAME`
fn parse_wheel(spec: &str) -> Option<(u64, i32)> {
    let (n, at) = spec.split_once('@')?;
    Some((at.parse().ok()?, n.trim().parse().ok()?))
}

struct Headless {
    frame: u64,
    mouse: MouseScript,
    limit: u64,
    presses: Vec<Press>,
    shots: Vec<(u64, PathBuf)>,
    autoplay: Option<(u64, u64)>,
    /// Raw key presses also press their buttons in the WASD layout.
    wasd: bool,
    renderer: Option<Renderer>,
    /// Output pixels per logical pixel for screenshots and frozen images.
    scale: u32,
}

impl Headless {
    /// The size the scene is drawn at: logical size times the detail scale,
    /// so screenshots show the extra detail of scaled bitmaps.
    fn out_size(&self, frame: &Frame) -> (u32, u32) {
        (frame.width * self.scale, frame.height * self.scale)
    }

    fn save(&mut self, frame: &Frame, path: &PathBuf) {
        let (w, h) = self.out_size(frame);
        let Some(r) = &mut self.renderer else { return };
        r.draw(frame, &frame.cmds, (w, h));
        let pixels = r.read_composited(w, h, frame.mix, frame.brightness);
        match image::save_buffer(path, &pixels, w, h, image::ColorType::Rgba8) {
            Ok(()) => eprintln!("saved {} ({} draw commands)", path.display(), frame.cmds.len()),
            Err(e) => eprintln!("could not save {}: {e}", path.display()),
        }
    }
}

impl Host for Headless {
    fn present(&mut self, frame: Frame, wait: bool) -> bool {
        let size = self.out_size(&frame);
        if let Some(r) = &mut self.renderer {
            r.apply(&frame);
            if frame.capture_freeze {
                r.draw(&frame, &frame.cmds, size);
                r.freeze();
            }
        }
        if !wait {
            return true;
        }
        self.frame += 1;
        let due: Vec<PathBuf> =
            self.shots.iter().filter(|(at, _)| *at == self.frame).map(|(_, p)| p.clone()).collect();
        for path in due {
            self.save(&frame, &path);
        }
        self.frame < self.limit
    }

    fn snapshot(&mut self, frame: Frame) -> Vec<u8> {
        match &mut self.renderer {
            Some(r) => {
                r.apply(&frame);
                r.snapshot(&frame, &frame.cmds)
            }
            None => Vec::new(),
        }
    }

    fn mouse(&mut self) -> Option<Mouse> {
        // Without scripted mouse input the game sees no mouse at all, so
        // runs that do not test it behave exactly as before.
        if self.mouse.is_empty() {
            return None;
        }
        Some(self.mouse.read(self.frame))
    }

    fn pressed(&mut self, button: &str) -> bool {
        let now = self.frame;
        if self.autoplay.is_some_and(|(from, to)| now >= from && now < to) {
            match (button, now % 90) {
                ("DOWN", 0) | ("C", 30) => return true,
                _ => {}
            }
        }
        let wasd = self.wasd;
        self.presses.iter().any(|p| {
            let held = now >= p.from && now < p.from + p.frames;
            held && (p.button == button
                || p.button.strip_prefix("key:").is_some_and(|k| {
                    rgx_core::keys::buttons_for_key(k, wasd).contains(&button)
                }))
        })
    }
}

fn parse_press(spec: &str) -> Option<Press> {
    let (button, when) = spec.split_once('@')?;
    let (from, frames) = match when.split_once('+') {
        Some((from, hold)) => (from.parse().ok()?, hold.parse().ok()?),
        None => (when.parse().ok()?, 1),
    };
    Some(Press { button: button.to_string(), from, frames })
}

fn main() {
    rgx_runtime::use_bundled_ruby();
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut args = std::env::args().skip(1);
    let mut game_dir = None;
    let mut limit = 600;
    let mut presses = Vec::new();
    let mut mouse = MouseScript::default();
    let mut wasd = true;
    let mut shots = Vec::new();
    let mut check_data = false;
    let mut autoplay = None;
    let mut scale = 1;
    let mut aspect = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--frames" => limit = args.next().and_then(|v| v.parse().ok()).unwrap_or(limit),
            "--press" => {
                let spec = args.next().unwrap_or_default();
                match parse_press(&spec) {
                    Some(p) => presses.push(p),
                    None => eprintln!("ignoring --press {spec:?}; expected BUTTON@FRAME[+HOLD]"),
                }
            }
            "--mouse" => {
                let spec = args.next().unwrap_or_default();
                match parse_mouse(&spec) {
                    Some(m) => mouse.moves.push(m),
                    None => eprintln!("ignoring --mouse {spec:?}; expected X,Y@FRAME"),
                }
            }
            "--click" => {
                let spec = args.next().unwrap_or_default();
                match parse_click(&spec) {
                    Some((click, at)) => {
                        mouse.clicks.push(click);
                        mouse.moves.extend(at);
                    }
                    None => eprintln!("ignoring --click {spec:?}; expected left|right|middle[:X,Y]@FRAME[+HOLD]"),
                }
            }
            "--wheel" => {
                let spec = args.next().unwrap_or_default();
                match parse_wheel(&spec) {
                    Some(w) => mouse.wheel.push(w),
                    None => eprintln!("ignoring --wheel {spec:?}; expected NOTCHES@FRAME (positive is up)"),
                }
            }
            "--shot" => {
                let spec = args.next().unwrap_or_default();
                match spec.split_once('=').and_then(|(f, p)| Some((f.parse().ok()?, cwd.join(p)))) {
                    Some(s) => shots.push(s),
                    None => eprintln!("ignoring --shot {spec:?}; expected FRAME=FILE.png"),
                }
            }
            "--check-data" => check_data = true,
            "--classic-keys" => wasd = false,
            "--scale" => scale = args.next().and_then(|v| v.parse().ok()).unwrap_or(1u32).clamp(1, 8),
            "--wide" => {
                let spec = args.next().unwrap_or_default();
                aspect = spec.split_once(':').and_then(|(w, h)| Some(w.parse::<f64>().ok()? / h.parse::<f64>().ok()?));
                if aspect.is_none() {
                    eprintln!("ignoring --wide {spec:?}; expected W:H such as 16:9");
                }
            }
            "--autoplay" => {
                let spec = args.next().unwrap_or_default();
                let (from, to) = spec.split_once('-').unwrap_or((&spec, ""));
                autoplay = from.parse().ok().map(|f| (f, to.parse().unwrap_or(u64::MAX)));
            }
            _ => game_dir = Some(PathBuf::from(arg)),
        }
    }
    let Some(game_dir) = game_dir else {
        eprintln!("usage: rgx-run <game-dir> [--frames N] [--press BUTTON@FRAME[+HOLD]]... [--shot FRAME=FILE.png]... [--autoplay FROM[-TO]] [--check-data] [--scale N] [--wide W:H] [--mouse X,Y@FRAME]... [--click BUTTON[:X,Y]@FRAME[+HOLD]]... [--wheel N@FRAME]... [--classic-keys]");
        std::process::exit(2);
    };
    let renderer = match rgx_gfx::render::headless_gpu() {
        Ok((device, queue)) => Some(Renderer::new(device, queue)),
        Err(e) => {
            eprintln!("no GPU ({e}); running without rendering");
            None
        }
    };
    let config = Config {
        game_dir: cwd.join(game_dir),
        rtp_dir: rgx_core::rtp::find(&cwd),
        mods_dir: cwd.join("mods"),
        save_dir: cwd.join("saves"),
        check_data,
        mute: true,
        scale,
        aspect,
    };
    let host = Box::new(Headless { frame: 0, mouse, limit, presses, shots, autoplay, wasd, renderer, scale });
    match rgx_runtime::run(config, host) {
        Ok(()) => eprintln!("stopped cleanly"),
        Err(report) => {
            eprintln!("script error:\n{report}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_specs_parse() {
        assert_eq!(parse_mouse("120,80@300"), Some((300, 120.0, 80.0)));
        assert_eq!(parse_mouse("120@300"), None);
        assert_eq!(parse_click("left@10"), Some(((mouse_button::LEFT, 10, 1), None)));
        assert_eq!(parse_click("Right:5,6@10+4"), Some(((mouse_button::RIGHT, 10, 4), Some((10, 5.0, 6.0)))));
        assert_eq!(parse_click("thumb@10"), None);
        assert_eq!(parse_wheel("-2@50"), Some((50, -2)));
    }

    #[test]
    fn scripted_mouse_reports_each_event_once() {
        let mut m = MouseScript::default();
        m.moves.push((10, 50.0, 60.0));
        m.clicks.push((mouse_button::LEFT, 12, 3));
        m.wheel.push((12, -1));
        let a = m.read(5);
        assert!(!a.inside && !a.moved && a.pressed == 0);
        let b = m.read(10);
        assert!(b.inside && b.moved && (b.x, b.y) == (50.0, 60.0));
        assert!(!m.read(10).moved, "a second read in the same frame has nothing new");
        let c = m.read(12);
        assert!(!c.moved && c.pressed == mouse_button::LEFT && c.held == mouse_button::LEFT && c.wheel == -1);
        let d = m.read(13);
        assert!(d.pressed == 0 && d.held == mouse_button::LEFT && d.wheel == 0);
        assert_eq!(m.read(15).held, 0);
    }
}
