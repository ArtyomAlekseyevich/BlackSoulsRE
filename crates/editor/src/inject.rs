//! Scripted pointer and keyboard input, for testing the editor as a user
//! would drive it. Steps become ordinary egui events, one per frame, so they
//! pass through the same hit-testing, dragging and shortcut code as a mouse.
//!
//! `--input "click tile:5,6; drag tile:2,2 tile:8,4; key ctrl+z; shot a.png"`
//!
//! Steps, separated by `;`:
//!   move T                  click T [left|right|middle]     dclick T
//!   drag T T [button]       scroll T AMOUNT                 down/up [button]
//!   key NAME[+mod..]        keydown NAME    keyup NAME      text STRING
//!   keydown MOD[+MOD..] / keyup: hold or let go of modifiers alone
//!   (`keydown shift; click tile:2,3; keyup shift` for a Shift+click)
//!   wait FRAMES             shot FILE.png                   close
//! A target T is `X,Y` in window points, `tile:X,Y` for a map tile's centre,
//! or `pal:COL,ROW` for a palette cell's centre.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};
use std::collections::VecDeque;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Px(f32, f32),
    Tile(f32, f32),
    Pal(f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Move(Target),
    /// A point part of the way from one target to another, for drags.
    Between(Target, Target, f32),
    Button(PointerButton, bool),
    /// Holds until enough time has passed since the last click that the next
    /// press cannot be taken for a double-click.
    Pace,
    Scroll(f32),
    Key(Key, Modifiers, bool),
    /// Modifiers held from now on (`keydown shift`), without a key.
    Mods(Modifiers),
    Text(String),
    Wait(u32),
    Shot(PathBuf),
    /// The window system asking the window to close, as when its close
    /// button or the desktop's close shortcut is used.
    Close,
}

/// Where the viewport and palette currently are, recorded as they draw.
#[derive(Debug, Clone, Copy, Default)]
pub struct Layout {
    pub view_origin: [f32; 2],
    pub pan: [f32; 2],
    pub zoom: f32,
    pub pal_origin: [f32; 2],
    pub pal_cell: f32,
}

const LAYOUT_ID: &str = "rgx.inject.layout";

pub fn record_view(ctx: &egui::Context, origin: [f32; 2], pan: [f32; 2], zoom: f32) {
    ctx.data_mut(|d| {
        let l: &mut Layout = d.get_temp_mut_or_default(egui::Id::new(LAYOUT_ID));
        l.view_origin = origin;
        l.pan = pan;
        l.zoom = zoom;
    });
}

pub fn record_palette(ctx: &egui::Context, origin: [f32; 2], cell: f32) {
    ctx.data_mut(|d| {
        let l: &mut Layout = d.get_temp_mut_or_default(egui::Id::new(LAYOUT_ID));
        l.pal_origin = origin;
        l.pal_cell = cell;
    });
}

impl Layout {
    pub fn resolve(&self, t: Target) -> Pos2 {
        match t {
            Target::Px(x, y) => Pos2::new(x, y),
            Target::Tile(x, y) => Pos2::new(
                self.view_origin[0] + self.pan[0] + (x + 0.5) * 32.0 * self.zoom,
                self.view_origin[1] + self.pan[1] + (y + 0.5) * 32.0 * self.zoom,
            ),
            Target::Pal(c, r) => Pos2::new(
                self.pal_origin[0] + (c + 0.5) * self.pal_cell,
                self.pal_origin[1] + (r + 0.5) * self.pal_cell,
            ),
        }
    }
}

fn pair(s: &str) -> Result<(f32, f32), String> {
    let (a, b) = s.split_once(',').ok_or(format!("expected X,Y in {s:?}"))?;
    let num = |v: &str| v.trim().parse::<f32>().map_err(|_| format!("bad number {v:?}"));
    Ok((num(a)?, num(b)?))
}

fn target(s: &str) -> Result<Target, String> {
    if let Some(rest) = s.strip_prefix("tile:") {
        pair(rest).map(|(x, y)| Target::Tile(x, y))
    } else if let Some(rest) = s.strip_prefix("pal:") {
        pair(rest).map(|(x, y)| Target::Pal(x, y))
    } else {
        pair(s).map(|(x, y)| Target::Px(x, y))
    }
}

fn button(s: Option<&str>) -> Result<PointerButton, String> {
    match s {
        None | Some("left") => Ok(PointerButton::Primary),
        Some("right") => Ok(PointerButton::Secondary),
        Some("middle") => Ok(PointerButton::Middle),
        Some(other) => Err(format!("unknown button {other:?}")),
    }
}

/// `ctrl+shift+z` style. Ctrl also sets the platform command modifier, as a
/// real key press does on Linux and Windows.
fn chord(s: &str) -> Result<(Key, Modifiers), String> {
    match chord_or_mods(s)? {
        (Some(k), m) => Ok((k, m)),
        (None, _) => Err(format!("no key in {s:?}")),
    }
}

/// A chord, or modifiers alone (`shift`, `ctrl+shift`).
fn chord_or_mods(s: &str) -> Result<(Option<Key>, Modifiers), String> {
    let mut mods = Modifiers::NONE;
    let mut key = None;
    for part in s.split('+') {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => {
                mods.ctrl = true;
                mods.command = true;
            }
            "shift" => mods.shift = true,
            "alt" => mods.alt = true,
            name => {
                let found = Key::ALL.iter().find(|k| k.name().eq_ignore_ascii_case(name)).copied();
                key = Some(found.ok_or(format!("unknown key {part:?}"))?);
            }
        }
    }
    Ok((key, mods))
}

pub fn parse(src: &str) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    for raw in src.split(';') {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (cmd, rest) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
        let args: Vec<&str> = rest.split_whitespace().collect();
        let arg = |i: usize| args.get(i).copied().ok_or(format!("{cmd}: missing argument"));
        match cmd {
            "move" => out.push(Step::Move(target(arg(0)?)?)),
            "click" | "dclick" => {
                let b = button(args.get(1).copied())?;
                out.push(Step::Move(target(arg(0)?)?));
                out.push(Step::Pace);
                for _ in 0..if cmd == "dclick" { 2 } else { 1 } {
                    out.push(Step::Button(b, true));
                    out.push(Step::Button(b, false));
                }
            }
            "drag" => {
                let (a, z) = (target(arg(0)?)?, target(arg(1)?)?);
                let b = button(args.get(2).copied())?;
                out.push(Step::Move(a));
                out.push(Step::Pace);
                out.push(Step::Button(b, true));
                for i in 1..=6 {
                    out.push(Step::Between(a, z, i as f32 / 6.0));
                }
                out.push(Step::Button(b, false));
            }
            "down" => out.push(Step::Button(button(args.first().copied())?, true)),
            "up" => out.push(Step::Button(button(args.first().copied())?, false)),
            "scroll" => {
                out.push(Step::Move(target(arg(0)?)?));
                out.push(Step::Scroll(arg(1)?.parse().map_err(|_| "scroll: bad amount".to_string())?));
            }
            "key" => {
                let (k, m) = chord(arg(0)?)?;
                out.push(Step::Key(k, m, true));
                out.push(Step::Key(k, m, false));
            }
            "keydown" | "keyup" => match chord_or_mods(arg(0)?)? {
                (Some(k), m) => out.push(Step::Key(k, m, cmd == "keydown")),
                (None, m) => out.push(Step::Mods(if cmd == "keydown" { m } else { Modifiers::NONE })),
            },
            "text" => out.push(Step::Text(rest.to_string())),
            "wait" => out.push(Step::Wait(arg(0)?.parse().map_err(|_| "wait: bad count".to_string())?)),
            "close" => out.push(Step::Close),
            "shot" => {
                // Let the result of the previous step reach the screen first.
                out.push(Step::Wait(3));
                out.push(Step::Shot(arg(0)?.into()));
            }
            other => return Err(format!("unknown input step {other:?}")),
        }
    }
    Ok(out)
}

pub struct Runner {
    steps: VecDeque<Step>,
    pos: Pos2,
    mods: Modifiers,
    wait: u32,
    /// A screenshot has been asked for and has not arrived yet.
    pending: Option<PathBuf>,
    /// Frames to idle at the start, so textures and layout settle.
    warmup: u32,
    last_release: std::time::Instant,
    pub log: Vec<String>,
}

impl Runner {
    pub fn new(steps: Vec<Step>) -> Runner {
        Runner {
            steps: steps.into(),
            pos: Pos2::ZERO,
            mods: Modifiers::NONE,
            wait: 0,
            pending: None,
            warmup: 30,
            last_release: std::time::Instant::now(),
            log: Vec::new(),
        }
    }

    /// Adds this frame's events. Returns true once every step is done.
    pub fn feed(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) -> bool {
        ctx.request_repaint();
        input.modifiers = self.mods;
        if let Some(path) = &self.pending {
            let image = input.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            });
            let Some(image) = image else { return false };
            let [w, h] = image.size;
            let saved = image::save_buffer(path, image.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8);
            self.log.push(match saved {
                Ok(()) => format!("shot {} ({w}x{h})", path.display()),
                Err(e) => format!("shot {} failed: {e}", path.display()),
            });
            self.pending = None;
        }
        if self.warmup > 0 {
            self.warmup -= 1;
            return false;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return false;
        }
        // Longer than the toolkit's triple-click window (twice its 0.3 s
        // double-click window), or a double-click soon after an earlier
        // click counts as a triple-click and is not reported as a double.
        // RGX_INPUT_FAST skips the gap, for stress runs where speed matters
        // more than looking like a person.
        let paced = std::env::var_os("RGX_INPUT_FAST").is_none();
        if paced && self.steps.front() == Some(&Step::Pace) && self.last_release.elapsed().as_millis() < 650 {
            return false;
        }
        let Some(step) = self.steps.pop_front() else { return true };
        let layout: Layout = ctx.data(|d| d.get_temp(egui::Id::new(LAYOUT_ID))).unwrap_or_default();
        match step {
            Step::Move(t) => {
                self.pos = layout.resolve(t);
                input.events.push(Event::PointerMoved(self.pos));
            }
            Step::Between(a, b, f) => {
                let (a, b) = (layout.resolve(a), layout.resolve(b));
                self.pos = a + (b - a) * f;
                input.events.push(Event::PointerMoved(self.pos));
            }
            Step::Pace => {}
            Step::Button(button, pressed) => {
                if !pressed {
                    self.last_release = std::time::Instant::now();
                }
                input.events.push(Event::PointerButton { pos: self.pos, button, pressed, modifiers: self.mods });
            }
            Step::Scroll(amount) => input.events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, amount),
                modifiers: self.mods,
            }),
            Step::Key(key, mods, pressed) => {
                // Modifiers stay down for as long as the key that carries them.
                self.mods = if pressed { mods } else { Modifiers::NONE };
                input.modifiers = mods;
                input.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods });
            }
            Step::Mods(mods) => {
                self.mods = mods;
                input.modifiers = mods;
            }
            Step::Text(s) => input.events.push(Event::Text(s)),
            Step::Wait(n) => self.wait = n,
            Step::Close => {
                let id = input.viewport_id;
                if let Some(v) = input.viewports.get_mut(&id) {
                    v.events.push(egui::ViewportEvent::Close);
                }
            }
            Step::Shot(path) => {
                self.pending = Some(path);
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps_and_targets() {
        let s = parse("click tile:5,6; drag 10,20 pal:1,2 right; key ctrl+shift+z; text hi there; shot a.png").unwrap();
        assert_eq!(s[0], Step::Move(Target::Tile(5.0, 6.0)));
        assert_eq!(s[1], Step::Pace);
        assert_eq!(s[2], Step::Button(PointerButton::Primary, true));
        assert_eq!(s[3], Step::Button(PointerButton::Primary, false));
        assert_eq!(s[4], Step::Move(Target::Px(10.0, 20.0)));
        assert_eq!(s[6], Step::Button(PointerButton::Secondary, true));
        assert_eq!(s[12], Step::Between(Target::Px(10.0, 20.0), Target::Pal(1.0, 2.0), 1.0));
        assert_eq!(s[13], Step::Button(PointerButton::Secondary, false));
        let Step::Key(key, mods, true) = s[14] else { panic!("expected a key press") };
        assert_eq!(key, Key::Z);
        assert!(mods.ctrl && mods.command && mods.shift && !mods.alt);
        assert_eq!(s[16], Step::Text("hi there".into()));
        assert_eq!(s.last(), Some(&Step::Shot("a.png".into())));
        assert!(parse("click").is_err());
        assert!(parse("key ctrl+nosuchkey").is_err());
        assert!(parse("key shift").is_err());
        let s = parse("keydown shift; keyup shift").unwrap();
        assert_eq!(s, [Step::Mods(Modifiers::SHIFT), Step::Mods(Modifiers::NONE)]);
        assert!(parse("frobnicate 1,2").is_err());
    }

    #[test]
    fn targets_resolve_through_the_layout() {
        let l = Layout { view_origin: [100.0, 50.0], pan: [10.0, -4.0], zoom: 0.5, pal_origin: [800.0, 300.0], pal_cell: 24.0 };
        assert_eq!(l.resolve(Target::Px(3.0, 4.0)), Pos2::new(3.0, 4.0));
        // Tile (2, 1) centre: (2.5 * 32 * 0.5, 1.5 * 32 * 0.5) = (40, 24).
        assert_eq!(l.resolve(Target::Tile(2.0, 1.0)), Pos2::new(150.0, 70.0));
        assert_eq!(l.resolve(Target::Pal(0.0, 2.0)), Pos2::new(812.0, 360.0));
    }
}
