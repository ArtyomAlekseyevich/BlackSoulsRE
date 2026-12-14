//! Lights in the editor, apart from the UI: presets, where each light sits,
//! the lights events add (comment tags and `[[graphic]]` rules, read-only
//! here), the ambient level, text settings for `--script`, and the rules
//! for saving `Lights/MapNNN.toml` into a mod.
//!
//! The viewport preview (`preview.rs`) renders these with the game's own
//! renderer, so it looks as the game does, shadows included.

use crate::doc::MapDoc;
use crate::rpg::Event;
use rgx_core::lights::{self as core, Cone, Fixture, Follow, LightDef, LightFile, Occluders, Sky, WindowDef, WindowStyle};
use rgx_formats::marshal::Value;
use std::path::Path;

pub const TILE: f32 = 32.0;

// ---- presets

/// Starting points for new lights. Each light preset comes with the
/// graphic of its source, so no light is placed without something visible
/// giving it off (`Magic` is the exception: it is meant to sit on glowing
/// map art). `Window` places a window in a wall instead of a light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// A torch in an iron sconce on a wall face.
    Torch,
    /// A torch on an iron pole, for open ground.
    StandingTorch,
    Lantern,
    Candle,
    Magic,
    Window,
}

impl Preset {
    pub const ALL: [Preset; 6] = [Preset::Torch, Preset::StandingTorch, Preset::Lantern, Preset::Candle, Preset::Magic, Preset::Window];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Torch => "torch",
            Preset::StandingTorch => "standing-torch",
            Preset::Lantern => "lantern",
            Preset::Candle => "candle",
            Preset::Magic => "glow",
            Preset::Window => "window",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::Torch => "Wall torch",
            Preset::StandingTorch => "Standing torch",
            Preset::Lantern => "Lantern",
            Preset::Candle => "Candle",
            Preset::Magic => "Magic glow",
            Preset::Window => "Window (in a wall)",
        }
    }

    pub fn from_name(s: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(s) || p.label().eq_ignore_ascii_case(s))
    }

    /// The preset's settings (position and id left at their defaults). For
    /// `Window` this is the light a default window lets in under the default sky.
    pub fn light(self) -> LightDef {
        let d = LightDef::default();
        match self {
            Preset::Torch => LightDef {
                radius: 4.5,
                color: [255, 154, 72],
                intensity: 1.15,
                falloff: 1.3,
                flicker: 0.3,
                height: 1.3,
                offset: [0.0, -7.0],
                sprite: Some(fixture(TORCH_SHEET, 0, 2)),
                ..d
            },
            Preset::StandingTorch => LightDef {
                radius: 4.5,
                color: [255, 154, 72],
                intensity: 1.15,
                falloff: 1.3,
                flicker: 0.3,
                height: 1.2,
                offset: [0.0, -10.0],
                sprite: Some(fixture(TORCH_SHEET, 1, 2)),
                ..d
            },
            Preset::Lantern => LightDef {
                radius: 4.5,
                color: [255, 226, 184],
                intensity: 0.95,
                flicker: 0.06,
                sprite: Some(fixture("!Flame", 0, 6)),
                ..d
            },
            Preset::Candle => LightDef {
                radius: 2.0,
                color: [255, 190, 110],
                intensity: 0.9,
                falloff: 1.4,
                flicker: 0.4,
                height: 0.5,
                sprite: Some(fixture("!Flame", 1, 6)),
                ..d
            },
            Preset::Magic => {
                LightDef { radius: 3.0, color: [120, 170, 255], intensity: 0.9, pulse: 0.3, pulse_period: 150.0, ..d }
            }
            Preset::Window => Preset::window(0.0, 0.0).light(&Sky::default()),
        }
    }

    /// A new window with its bottom-left corner at tile (x, y).
    pub fn window(x: f32, y: f32) -> WindowDef {
        WindowDef { x, y, style: WindowStyle::Arched, width: 1.0, height: 1.0, drop: 0.0, length: 5.0, ..Default::default() }
    }
}

/// The lighting mod's torch sheet (`Graphics/Characters/!WallTorch.png`,
/// drawn by `crates/tools/art/wall_torch.py`): index 0 is a wall torch
/// (direction 2 on a wall facing the viewer, 4 and 6 on east and west
/// walls), index 1 a standing torch.
pub const TORCH_SHEET: &str = "!WallTorch";

fn fixture(name: &str, index: u32, direction: u32) -> Fixture {
    Fixture { name: name.into(), index, direction, animate: true }
}

/// Map-wide presets for the ambient level. All light comes from sources
/// (lights, windows, the sky), so a dark map is black outside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ambient {
    /// Black outside the light of sources.
    Sources,
    /// Back to no darkening at all.
    Clear,
}

impl Ambient {
    pub const ALL: [Ambient; 2] = [Ambient::Sources, Ambient::Clear];

    pub fn label(self) -> &'static str {
        match self {
            Ambient::Sources => "Lit only by sources",
            Ambient::Clear => "As drawn (no darkening)",
        }
    }

    pub fn hover(self) -> &'static str {
        match self {
            Ambient::Sources => "Ambient black, darkness 1: only lights, windows and the sky light the map",
            Ambient::Clear => "Darkness 0: the map looks as drawn, lights only add to it",
        }
    }

    pub fn from_name(s: &str) -> Option<Ambient> {
        match s.to_ascii_lowercase().as_str() {
            "sources" | "dark" | "dungeon" => Some(Ambient::Sources),
            "clear" | "none" | "drawn" => Some(Ambient::Clear),
            _ => None,
        }
    }

    pub fn apply(self, f: &mut LightFile) {
        let d = LightFile::default();
        match self {
            Ambient::Sources => {
                f.ambient = [0, 0, 0];
                f.darkness = 1.0;
            }
            Ambient::Clear => {
                f.ambient = d.ambient;
                f.darkness = d.darkness;
            }
        }
    }
}

/// Quick settings for the map's sky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkyPreset {
    Day,
    Overcast,
    Dusk,
    Night,
    /// No sky light at all (underground).
    None,
}

impl SkyPreset {
    pub const ALL: [SkyPreset; 5] = [SkyPreset::Day, SkyPreset::Overcast, SkyPreset::Dusk, SkyPreset::Night, SkyPreset::None];

    pub fn name(self) -> &'static str {
        match self {
            SkyPreset::Day => "day",
            SkyPreset::Overcast => "overcast",
            SkyPreset::Dusk => "dusk",
            SkyPreset::Night => "night",
            SkyPreset::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SkyPreset::Day => "Day",
            SkyPreset::Overcast => "Overcast",
            SkyPreset::Dusk => "Dusk",
            SkyPreset::Night => "Moonlit night",
            SkyPreset::None => "No sky (underground)",
        }
    }

    pub fn from_name(s: &str) -> Option<SkyPreset> {
        let s = s.to_ascii_lowercase();
        SkyPreset::ALL.into_iter().find(|p| p.name() == s || p.label().eq_ignore_ascii_case(&s)).or(match s.as_str() {
            "moon" | "moonlit" => Some(SkyPreset::Night),
            "underground" => Some(SkyPreset::None),
            _ => None,
        })
    }

    /// Sets colour, intensity, direction and sun shadows; whether the map is
    /// outdoors is left alone, except that no sky is never outdoors.
    pub fn apply(self, s: &mut Sky) {
        let (color, intensity, direction, shadows) = match self {
            SkyPreset::Day => ([255, 244, 224], 1.0, 105.0, true),
            SkyPreset::Overcast => ([196, 206, 222], 0.6, 90.0, false),
            SkyPreset::Dusk => ([255, 150, 88], 0.7, 150.0, true),
            SkyPreset::Night => ([110, 140, 220], 0.3, 75.0, true),
            SkyPreset::None => {
                s.intensity = 0.0;
                s.outdoor = false;
                return;
            }
        };
        s.color = color;
        s.intensity = intensity;
        s.direction = direction;
        s.shadows = shadows;
    }
}

/// The rendering settings of a light file back at their defaults.
pub fn reset_rendering(f: &mut LightFile) {
    let d = LightFile::default();
    f.bounce = d.bounce;
    f.bloom = d.bloom;
    f.relief = d.relief;
    f.contact = d.contact;
    f.exposure = d.exposure;
    f.saturation = d.saturation;
    f.contrast = d.contrast;
    f.character_shadows = d.character_shadows;
}

/// An id for a new light: `prefix` plus the first number no light uses.
pub fn new_id(f: &LightFile, prefix: &str) -> String {
    (1..).map(|n| format!("{prefix}{n}")).find(|id| !f.lights.iter().any(|l| &l.id == id)).unwrap_or_default()
}

/// An id for a new window: `prefix` plus the first number no window uses.
pub fn new_window_id(f: &LightFile, prefix: &str) -> String {
    (1..).map(|n| format!("{prefix}{n}")).find(|id| !f.windows.iter().any(|w| &w.id == id)).unwrap_or_default()
}

/// Whether a file light shows where it comes from: it draws a graphic,
/// follows something (the player's lantern, a glowing event), or sits on
/// an event whose graphic a `[[graphic]]` rule lights.
pub fn has_visible_source(doc: &MapDoc, l: &LightDef) -> bool {
    if l.sprite.is_some() || l.follow != Follow::None {
        return true;
    }
    let (tx, ty) = (l.x.round() as i32, l.y.round() as i32);
    doc.map.events.iter().filter(|e| e.x == tx && e.y == ty).any(|e| {
        let Some(g) = e.start_page().map(|p| &p.graphic) else { return false };
        !g.character_name.is_empty()
            && doc.lights.graphics.iter().any(|r| r.name == g.character_name && r.index.is_none_or(|n| n as i32 == g.character_index))
    })
}

/// Whether a file sets anything at all (an empty one changes nothing).
pub fn is_empty(f: &LightFile) -> bool {
    *f == LightFile::default()
}

// ---- positions

/// What `follow` lights attach to in the editor: events at their tiles,
/// the player at a preview spot (the start position when it is on this map).
pub struct Scene<'a> {
    pub events: &'a [Event],
    /// Tile coordinates (fractions allowed).
    pub player: [f32; 2],
}

impl Scene<'_> {
    /// Map pixel of what a light is anchored to, before its offset; `None`
    /// when it follows an event that does not exist.
    pub fn anchor(&self, l: &LightDef) -> Option<[f32; 2]> {
        let tile = match l.follow {
            Follow::None => [l.x, l.y],
            Follow::Player => self.player,
            Follow::Event(id) => {
                let e = self.events.iter().find(|e| e.id == id)?;
                [e.x as f32, e.y as f32]
            }
        };
        Some([tile[0] * TILE + TILE / 2.0, tile[1] * TILE + TILE / 2.0])
    }

    /// Map pixel where the light shines from.
    pub fn pos(&self, l: &LightDef) -> Option<[f32; 2]> {
        let a = self.anchor(l)?;
        Some([a[0] + l.offset[0], a[1] + l.offset[1]])
    }
}

// ---- event lights (read-only in the editor)

/// Where a light comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `[[light]]` number i of the file.
    File(usize),
    /// The n-th `<light ...>` tag in the comments of event `event`.
    Tag { event: u32, n: usize },
    /// `[[graphic]]` rule `rule` matching event `event`.
    Rule { event: u32, rule: usize },
}

/// A light with what the game names it by (for its flicker seed).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub source: Source,
    pub light: LightDef,
    pub seed: u64,
}

/// The game's seed for a light name (`RGX.light_seed`: kept within what a
/// Ruby float holds exactly).
pub fn seed_of(name: &str) -> u64 {
    core::seed(name) & 0xf_ffff_ffff_ffff
}

/// Ruby's `String#to_f`: the longest leading number, else 0.
fn ruby_f(s: &str) -> f32 {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && (b[*i].is_ascii_digit() || (b[*i] == b'_' && *i > s)) {
            *i += 1;
        }
        *i > s
    };
    let int = digits(&mut i);
    let mut end = if int { i } else { 0 };
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        if digits(&mut j) {
            i = j;
            end = i;
        }
    }
    if end > 0 && i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if digits(&mut j) {
            end = j;
        }
    }
    t[..end].replace('_', "").parse().unwrap_or(0.0)
}

/// Ruby's `String#to_i(16)` on two characters: leading hex digits, else 0.
fn ruby_hex(s: &str) -> u8 {
    let mut v = 0u32;
    for c in s.chars() {
        match c.to_digit(16) {
            Some(d) => v = v * 16 + d,
            None => break,
        }
    }
    v.min(255) as u8
}

/// `color(raw)` of light.rb for text: six hex digits (a `#` anywhere is
/// dropped), anything else is white.
fn tag_color(raw: &str) -> [u8; 3] {
    let hex: String = raw.chars().filter(|&c| c != '#').collect();
    if hex.chars().count() != 6 {
        return [255, 255, 255];
    }
    let chars: Vec<char> = hex.chars().collect();
    let pair = |i: usize| ruby_hex(&chars[i..i + 2].iter().collect::<String>());
    [pair(0), pair(2), pair(4)]
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `key=value` pairs as light.rb's `parse_tag` scans them:
/// `(\w+)\s*=\s*("[^"]*"|\S+)`, quotes removed.
fn tag_pairs(attrs: &str) -> Vec<(String, String)> {
    let b = attrs.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !is_word(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && is_word(b[i]) {
            i += 1;
        }
        let key = &attrs[start..i];
        let mut j = i;
        while j < b.len() && is_space(b[j]) {
            j += 1;
        }
        if j >= b.len() || b[j] != b'=' {
            continue;
        }
        j += 1;
        while j < b.len() && is_space(b[j]) {
            j += 1;
        }
        if j >= b.len() {
            continue;
        }
        let quoted = if b[j] == b'"' { attrs[j + 1..].find('"').map(|k| j + 1 + k + 1) } else { None };
        let end = match quoted {
            Some(e) => e,
            None => {
                let mut e = j;
                while e < b.len() && !is_space(b[e]) {
                    e += 1;
                }
                e
            }
        };
        if end == j {
            continue;
        }
        out.push((key.to_ascii_lowercase(), attrs[j..end].replace('"', "")));
        i = end;
    }
    out
}

/// The `<light ...>` tags in a comment text, as light.rb reads them (each
/// follows the event; position and id are left at their defaults).
pub fn parse_tags(text: &str) -> Vec<LightDef> {
    let lower = text.to_ascii_lowercase();
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(k) = lower[from..].find("<light") {
        let at = from + k;
        let after = at + "<light".len();
        from = at + 1;
        if after < b.len() && is_word(b[after]) {
            continue;
        }
        let Some(close) = text[after..].find('>') else { continue };
        let attrs = &text[after..after + close];
        from = after + close + 1;
        let mut l = LightDef::default();
        for (key, raw) in tag_pairs(attrs) {
            let list = || raw.split(',').map(ruby_f).collect::<Vec<f32>>();
            match key.as_str() {
                "color" => l.color = tag_color(&raw),
                "shadows" => l.shadows = Some(!["0", "false", "off", "no"].contains(&raw.to_lowercase().as_str())),
                "offset" => {
                    let v = list();
                    l.offset = [v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0)];
                }
                "cone" => {
                    let v = list();
                    l.cone = Some(Cone {
                        direction: v.first().copied().unwrap_or(90.0),
                        spread: v.get(1).copied().unwrap_or(60.0),
                        softness: v.get(2).copied().unwrap_or(15.0),
                    });
                }
                "switch" => l.switch = Some(ruby_f(&raw).max(0.0) as u32),
                "radius" => l.radius = ruby_f(&raw),
                "intensity" => l.intensity = ruby_f(&raw),
                "falloff" => l.falloff = ruby_f(&raw),
                "flicker" => l.flicker = ruby_f(&raw),
                "pulse" => l.pulse = ruby_f(&raw),
                "pulse_period" => l.pulse_period = ruby_f(&raw),
                "size" => l.size = ruby_f(&raw),
                _ => {}
            }
        }
        out.push(l);
    }
    out
}

fn int(v: Option<&Value>) -> Option<i64> {
    v.and_then(Value::as_int)
}

/// The comment text of an event page (codes 108 and 408), lines joined.
pub fn comment_text(list: &[Value]) -> String {
    let lines: Vec<String> = list
        .iter()
        .filter(|c| matches!(int(c.ivar("@code")), Some(108 | 408)))
        .map(|c| {
            let p = c.ivar("@parameters").and_then(Value::as_array).and_then(|p| p.first());
            match p {
                Some(Value::Str(b)) => String::from_utf8_lossy(b).into_owned(),
                Some(Value::Int(n)) => n.to_string(),
                _ => String::new(),
            }
        })
        .collect();
    lines.join("\n")
}

/// Every light of the map: the file's, then those its events add through
/// comment tags and `[[graphic]]` rules. Events count with the page a new
/// game shows; one that shows none adds nothing.
pub fn all(doc: &MapDoc) -> Vec<Entry> {
    let f = &doc.lights;
    let mut out: Vec<Entry> = f
        .lights
        .iter()
        .enumerate()
        .map(|(i, l)| Entry { source: Source::File(i), light: l.clone(), seed: seed_of(&format!("file:{}", l.id)) })
        .collect();
    let map = doc.id;
    for ev in &doc.map.events {
        let Some(shown) = ev.start_index() else { continue };
        if let Some(list) = crate::cmdui::page_list(doc, ev.id, shown) {
            for (n, mut l) in parse_tags(&comment_text(list)).into_iter().enumerate() {
                l.follow = Follow::Event(ev.id);
                l.id = format!("event {}: tag {}", ev.id, n + 1);
                out.push(Entry { source: Source::Tag { event: ev.id, n }, light: l, seed: seed_of(&format!("event:{map}:{}:{n}", ev.id)) });
            }
        }
        let g = &ev.pages[shown].graphic;
        if g.character_name.is_empty() || g.tile_id > 0 {
            continue;
        }
        for (i, rule) in f.graphics.iter().enumerate() {
            if rule.name == g.character_name && rule.index.is_none_or(|n| n as i32 == g.character_index) {
                let mut l = rule.light.clone();
                l.follow = Follow::Event(ev.id);
                l.id = format!("event {}: {}", ev.id, rule.name);
                out.push(Entry { source: Source::Rule { event: ev.id, rule: i }, light: l, seed: seed_of(&format!("graphic:{map}:{}:{i}", ev.id)) });
            }
        }
    }
    out
}

// ---- preview maths

/// A light as the renderer gets it: map pixels, flicker and pulse applied.
/// Only the tests use it, to check `preview.rs` against light.rb's maths.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lit {
    pub pos: [f32; 2],
    pub radius: f32,
    /// 0..1 per channel.
    pub color: [f32; 3],
    pub intensity: f32,
    pub falloff: f32,
    /// Direction (x, y), cosine of the outer edge, cosine of the inner edge.
    pub cone: Option<[f32; 4]>,
}

/// light.rb `rgx_emit` and gfx `pack`: one light at `frame`.
#[cfg(test)]
pub fn animate(l: &LightDef, seed: u64, frame: u64, pos: [f32; 2]) -> Lit {
    let k = if l.flicker > 0.0 { core::flicker(seed, frame, l.flicker) } else { 1.0 };
    let p = if l.pulse > 0.0 { core::pulse(frame, l.pulse, l.pulse_period) } else { 1.0 };
    let intensity = l.intensity * k * p;
    let radius = l.radius * TILE * (1.0 - 0.12 * (1.0 - k));
    let cone = l.cone.and_then(|c| {
        let pi = std::f32::consts::PI;
        let deg = pi / 180.0;
        let half = c.spread * deg / 2.0;
        if !(half > 0.0 && half < pi) {
            return None;
        }
        let soft = (c.softness * deg).max(0.01);
        let outer = (half + soft * 0.5).min(pi);
        let inner = (half - soft * 0.5).max(0.0);
        let d = c.direction * deg;
        Some([d.cos(), d.sin(), outer.cos(), inner.cos()])
    });
    let color = l.color.map(|c| c as f32 / 255.0);
    Lit { pos, radius, color, intensity, falloff: l.falloff, cone }
}

/// The level of unlit areas, per channel (1 leaves the map as drawn).
pub fn ambient_mult(f: &LightFile) -> [f32; 3] {
    f.ambient.map(|c| 1.0 - f.darkness + f.darkness * c as f32 / 255.0)
}

// ---- text settings (for --script)

fn parse_num(v: &str, key: &str) -> Result<f32, String> {
    v.trim().parse::<f32>().ok().filter(|n| n.is_finite()).ok_or(format!("{key}: bad number {v:?}"))
}

fn parse_pair(v: &str, key: &str) -> Result<[f32; 2], String> {
    let (a, b) = v.split_once(',').ok_or(format!("{key}: expected x,y"))?;
    Ok([parse_num(a, key)?, parse_num(b, key)?])
}

/// Sets one light setting from text, as the file names it:
/// `radius=4`, `color=#ffb060`, `cone=90,60,20` or `cone=none`,
/// `shadows=on|off|inherit`, `follow=player|none|<event id>`,
/// `offset=0,-8`, `switch=<n>|none`, `id=<name>`, `height=1.5`,
/// `sprite=none|NAME[,INDEX[,DIR[,on|off]]]` (the visible source: a
/// character cell; `on` animates it), and the other numbers.
pub fn set_key(l: &mut LightDef, key: &str, v: &str) -> Result<(), String> {
    match key {
        "height" => l.height = parse_num(v, key)?.clamp(0.0, 16.0),
        "sprite" => l.sprite = parse_sprite(v)?,
        "x" => l.x = parse_num(v, key)?,
        "y" => l.y = parse_num(v, key)?,
        "radius" => l.radius = parse_num(v, key)?.max(0.0),
        "intensity" => l.intensity = parse_num(v, key)?,
        "falloff" => l.falloff = parse_num(v, key)?,
        "flicker" => l.flicker = parse_num(v, key)?.clamp(0.0, 1.0),
        "pulse" => l.pulse = parse_num(v, key)?.clamp(0.0, 1.0),
        "pulse_period" => l.pulse_period = parse_num(v, key)?.max(1.0),
        "size" => l.size = parse_num(v, key)?.max(0.0),
        "color" => l.color = parse_color(v, key)?,
        "id" => l.id = v.to_string(),
        "offset" => l.offset = parse_pair(v, key)?,
        "cone" => {
            l.cone = if v == "none" {
                None
            } else {
                let n: Vec<f32> = v.split(',').map(|p| parse_num(p, key)).collect::<Result<_, _>>()?;
                let d = Cone { direction: 90.0, spread: 60.0, softness: 15.0 };
                Some(Cone {
                    direction: n.first().copied().unwrap_or(d.direction),
                    spread: n.get(1).copied().unwrap_or(d.spread),
                    softness: n.get(2).copied().unwrap_or(d.softness),
                })
            }
        }
        "shadows" => l.shadows = parse_tristate(v, key)?,
        "follow" => {
            l.follow = match v {
                "player" => Follow::Player,
                "none" => Follow::None,
                n => Follow::Event(n.parse().ok().filter(|&n| n > 0).ok_or(format!("follow: expected player, none or an event id, found {v:?}"))?),
            }
        }
        "switch" => l.switch = parse_switch(v)?,
        _ => return Err(format!("unknown light setting {key:?}")),
    }
    Ok(())
}

fn parse_bool(v: &str, key: &str) -> Result<bool, String> {
    match v {
        "on" | "true" | "1" | "yes" => Ok(true),
        "off" | "false" | "0" | "no" => Ok(false),
        _ => Err(format!("{key}: expected on or off, found {v:?}")),
    }
}

fn parse_tristate(v: &str, key: &str) -> Result<Option<bool>, String> {
    match v {
        "inherit" | "default" => Ok(None),
        v => parse_bool(v, key).map(Some).map_err(|_| format!("{key}: expected on, off or inherit, found {v:?}")),
    }
}

fn parse_switch(v: &str) -> Result<Option<u32>, String> {
    match v {
        "none" | "0" => Ok(None),
        n => Ok(Some(n.parse().map_err(|_| format!("switch: bad number {v:?}"))?)),
    }
}

fn parse_color(v: &str, key: &str) -> Result<[u8; 3], String> {
    core::parse_hex(v).ok_or(format!("{key}: expected #rrggbb, found {v:?}"))
}

/// `none` or `NAME[,INDEX[,DIR[,on|off]]]`.
fn parse_sprite(v: &str) -> Result<Option<Fixture>, String> {
    if v == "none" {
        return Ok(None);
    }
    let parts: Vec<&str> = v.split(',').map(str::trim).collect();
    let name = parts[0];
    if name.is_empty() || parts.len() > 4 {
        return Err(format!("sprite: expected none or NAME[,INDEX[,DIR[,on|off]]], found {v:?}"));
    }
    let index = match parts.get(1) {
        Some(n) => n.parse().ok().filter(|&n: &u32| n < 8).ok_or(format!("sprite: index must be 0..7, found {n:?}"))?,
        None => 0,
    };
    let direction = match parts.get(2) {
        Some(n) => n.parse().ok().filter(|n| matches!(n, 2 | 4 | 6 | 8)).ok_or(format!("sprite: direction must be 2, 4, 6 or 8, found {n:?}"))?,
        None => 2,
    };
    let animate = match parts.get(3) {
        Some(a) => parse_bool(a, "sprite animate")?,
        None => name.starts_with('!'),
    };
    Ok(Some(Fixture { name: name.to_string(), index, direction, animate }))
}

/// A torch in an iron sconce on a wall facing the viewer, animated.
pub fn torch_flame() -> Fixture {
    fixture(TORCH_SHEET, 0, 2)
}

/// Sets one window setting from text, as the file names it: `id=<name>`,
/// `x`, `y`, `width`, `height`, `drop`, `length`, `intensity` (numbers, tiles),
/// `style=arched|square|slit|round|none`, `direction=<degrees>|sky`,
/// `color=#rrggbb|sky`, `shadows=on|off|inherit`, `switch=<n>|none`.
pub fn set_window_key(w: &mut WindowDef, key: &str, v: &str) -> Result<(), String> {
    match key {
        "id" => w.id = v.to_string(),
        "x" => w.x = parse_num(v, key)?,
        "y" => w.y = parse_num(v, key)?,
        "width" => w.width = parse_num(v, key)?.max(0.25),
        "height" => w.height = parse_num(v, key)?.max(0.25),
        "drop" => w.drop = parse_num(v, key)?.max(0.0),
        "length" => w.length = parse_num(v, key)?.max(0.0),
        "intensity" => w.intensity = parse_num(v, key)?.max(0.0),
        "style" => {
            w.style = WindowStyle::from_name(v).ok_or(format!("style: expected arched, square, slit, round or none, found {v:?}"))?
        }
        "direction" => w.direction = if v == "sky" { None } else { Some(parse_num(v, key)?.rem_euclid(360.0)) },
        "color" => w.color = if v == "sky" { None } else { Some(parse_color(v, key)?) },
        "shadows" => w.shadows = parse_tristate(v, key)?,
        "switch" => w.switch = parse_switch(v)?,
        _ => return Err(format!("unknown window setting {key:?}")),
    }
    Ok(())
}

/// Sets one sky setting from text: `color=#rrggbb`, `intensity`,
/// `direction` (degrees), `outdoor=on|off`, `shadows=on|off`.
pub fn set_sky_key(s: &mut Sky, key: &str, v: &str) -> Result<(), String> {
    match key {
        "color" => s.color = parse_color(v, key)?,
        "intensity" => s.intensity = parse_num(v, key)?.max(0.0),
        "direction" => s.direction = parse_num(v, key)?.rem_euclid(360.0),
        "outdoor" => s.outdoor = parse_bool(v, key)?,
        "shadows" => s.shadows = parse_bool(v, key)?,
        _ => return Err(format!("unknown sky setting {key:?}")),
    }
    Ok(())
}

/// Sets one map-wide setting from text, as the file names it: `ambient`
/// (#rrggbb), `darkness`, `glow`, `shadows=on|off`,
/// `occluders=walls|impassable|none`, `shadow_length`, `bounce`, `bloom`,
/// `relief`, `contact`, `exposure`, `saturation`, `contrast`,
/// `character_shadows=on|off`.
pub fn set_map_key(f: &mut LightFile, key: &str, v: &str) -> Result<(), String> {
    let unit = |v: &str| parse_num(v, key).map(|n| n.clamp(0.0, 1.0));
    match key {
        "ambient" => f.ambient = parse_color(v, key)?,
        "darkness" => f.darkness = unit(v)?,
        "glow" => f.glow = parse_num(v, key)?.max(0.0),
        "shadows" => f.shadows = parse_bool(v, key)?,
        "occluders" => {
            f.occluders = match v {
                "walls" => Occluders::Walls,
                "impassable" => Occluders::Impassable,
                "none" => Occluders::None,
                _ => return Err(format!("occluders: expected walls, impassable or none, found {v:?}")),
            }
        }
        "shadow_length" => f.shadow_length = parse_num(v, key)?.max(0.0),
        "bounce" => f.bounce = unit(v)?,
        "bloom" => f.bloom = unit(v)?,
        "relief" => f.relief = unit(v)?,
        "contact" => f.contact = unit(v)?,
        "exposure" => f.exposure = parse_num(v, key)?.max(0.0),
        "saturation" => f.saturation = parse_num(v, key)?.max(0.0),
        "contrast" => f.contrast = parse_num(v, key)?.max(0.0),
        "character_shadows" => f.character_shadows = parse_bool(v, key)?,
        _ => return Err(format!("unknown map lighting setting {key:?}")),
    }
    Ok(())
}

// ---- saving

/// What saving does with a mod's light file.
#[derive(Debug, Clone, PartialEq)]
pub enum SaveAction {
    Nothing,
    Write(String),
    Delete,
}

/// `has` says whether the mod has the file, `below` whether the game or
/// another mod provides one. With nothing set the mod's file goes, unless
/// it must stay (empty) to hide the one below.
pub fn save_action(f: &LightFile, has: bool, below: bool) -> SaveAction {
    if !is_empty(f) {
        SaveAction::Write(core::write(f))
    } else if below {
        SaveAction::Write(String::new())
    } else if has {
        SaveAction::Delete
    } else {
        SaveAction::Nothing
    }
}

/// Carries out [`save_action`] for the file at `path`. Returns what was done,
/// for the log.
pub fn save(path: &Path, f: &LightFile, below: bool) -> std::io::Result<Option<String>> {
    match save_action(f, path.is_file(), below) {
        SaveAction::Nothing => Ok(None),
        SaveAction::Delete => {
            std::fs::remove_file(path)?;
            Ok(Some(format!("Deleted {} (no lights left)", path.display())))
        }
        SaveAction::Write(text) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut tmp = path.as_os_str().to_owned();
            tmp.push(".tmp");
            std::fs::write(&tmp, &text)?;
            std::fs::rename(&tmp, path)?;
            Ok(Some(if text.is_empty() {
                format!("Saved {} empty (hides the light file below it)", path.display())
            } else {
                format!("Saved {} light(s) to {}", f.lights.len(), path.display())
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::{obj, synthetic_map};

    fn doc() -> MapDoc {
        MapDoc::new(7, synthetic_map(), &mut Vec::new()).unwrap()
    }

    fn torch(x: f32, y: f32) -> LightDef {
        // A bare light: tests add the visible source themselves.
        LightDef { id: "torch1".into(), x, y, radius: 4.0, offset: [0.0, 0.0], sprite: None, ..Preset::Torch.light() }
    }

    #[test]
    fn edits_undo_redo_and_merge() {
        let mut d = doc();
        assert!(!d.dirty());
        d.edit_lights(None, |f| f.lights.push(torch(1.0, 1.0)));
        assert!(d.dirty() && d.lights_changed());
        assert!(!d.map_changed(), "lights do not touch the map file");
        // A drag: many changes, one step.
        d.seal();
        for i in 1..=10 {
            d.edit_lights(Some("drag:0".into()), |f| f.lights[0].x = 1.0 + i as f32 * 0.1);
        }
        d.seal_lights();
        d.edit_lights(Some("drag:0".into()), |f| f.lights[0].y = 3.0);
        assert_eq!(d.lights.lights[0].x, 2.0);
        assert_eq!(d.undo(), Some(false));
        assert_eq!((d.lights.lights[0].x, d.lights.lights[0].y), (2.0, 1.0), "sealed: a separate step");
        d.undo();
        assert_eq!(d.lights.lights[0].x, 1.0, "the whole drag undoes at once");
        d.undo();
        assert!(d.lights.lights.is_empty());
        assert!(!d.dirty() && !d.lights_changed());
        d.redo();
        d.redo();
        assert_eq!(d.lights.lights[0].x, 2.0);
        // Settings of the map and of a light mix with other edits.
        d.edit_lights(None, |f| Ambient::Sources.apply(f));
        d.move_event(1, 3, 2);
        d.undo();
        d.undo();
        assert_eq!(d.lights.darkness, 0.0);
        // Unchanged results add no step.
        let n = d.can_undo();
        d.edit_lights(None, |_| {});
        assert_eq!(d.can_undo(), n);
        d.mark_saved();
        d.lights_saved();
        assert!(!d.lights_changed());
    }

    #[test]
    fn new_ids_are_unique() {
        let mut f = LightFile::default();
        assert_eq!(new_id(&f, "torch"), "torch1");
        f.lights.push(torch(0.0, 0.0));
        f.lights.push(LightDef { id: "torch3".into(), ..Default::default() });
        assert_eq!(new_id(&f, "torch"), "torch2");
        assert_eq!(new_id(&f, "candle"), "candle1");
    }

    #[test]
    fn save_rules() {
        let empty = LightFile::default();
        let mut some = LightFile::default();
        some.darkness = 0.5;
        assert_eq!(save_action(&empty, false, false), SaveAction::Nothing);
        assert_eq!(save_action(&empty, true, false), SaveAction::Delete);
        assert_eq!(save_action(&empty, true, true), SaveAction::Write(String::new()), "an empty file hides the one below");
        assert_eq!(save_action(&empty, false, true), SaveAction::Write(String::new()));
        assert_eq!(save_action(&some, false, false), SaveAction::Write("darkness = 0.5\n".into()));

        let dir = std::env::temp_dir().join(format!("rgx-lights-test-{}", std::process::id()));
        let path = dir.join("Lights/Map007.toml");
        let _ = std::fs::remove_dir_all(&dir);
        some.lights.push(torch(2.0, 3.5));
        assert!(save(&path, &some, false).unwrap().is_some());
        let (back, problems) = core::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(problems.is_empty());
        assert_eq!(back, some);
        assert_eq!(save(&path, &empty, true).unwrap().map(|m| m.contains("empty")), Some(true));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        assert!(save(&path, &empty, false).unwrap().is_some());
        assert!(!path.exists());
        assert_eq!(save(&path, &empty, false).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn animate_follows_light_rb() {
        let l = animate(&torch(0.0, 0.0), 1, 0, [100.0, 100.0]);
        assert_eq!(l.radius, 4.0 * TILE * (1.0 - 0.12 * (1.0 - core::flicker(1, 0, 0.3))));
        // A 60 degree spread pointing down; a full circle is a point light.
        let def = LightDef { radius: 4.0, cone: Some(Cone { direction: 90.0, spread: 60.0, softness: 10.0 }), ..Default::default() };
        let c = animate(&def, 0, 0, [0.0, 0.0]).cone.unwrap();
        assert!(c[0].abs() < 1e-6 && (c[1] - 1.0).abs() < 1e-6 && c[2] < c[3]);
        let full = LightDef { cone: Some(Cone { direction: 0.0, spread: 360.0, softness: 0.0 }), ..def };
        assert!(animate(&full, 0, 0, [0.0, 0.0]).cone.is_none());
    }

    #[test]
    fn ambient_level() {
        assert_eq!(ambient_mult(&LightFile::default()), [1.0; 3], "no darkness leaves the map as drawn");
        let f = LightFile { darkness: 1.0, ambient: [51, 102, 204], ..Default::default() };
        let a = ambient_mult(&f);
        assert!((a[0] - 0.2).abs() < 1e-6 && (a[2] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn comment_tags_parse_like_the_game() {
        let tags = parse_tags("a lamp <light radius=3 color=#ffb060 flicker=0.3>\n<LIGHT offset=0,-8 cone=90 shadows=off switch=12>");
        assert_eq!(tags.len(), 2);
        let a = &tags[0];
        assert_eq!((a.radius, a.color, a.flicker), (3.0, [0xff, 0xb0, 0x60], 0.3));
        assert_eq!(a.intensity, 1.0, "defaults for the rest");
        let b = &tags[1];
        assert_eq!(b.offset, [0.0, -8.0]);
        assert_eq!(b.cone, Some(Cone { direction: 90.0, spread: 60.0, softness: 15.0 }), "missing cone values default");
        assert_eq!((b.shadows, b.switch), (Some(false), Some(12)));
        // Quotes, spaces around `=`, Ruby's to_f, odd colours, case.
        let t = parse_tags("<light Radius = \"2.5\" intensity=1.5x color=red pulse=.5 size=1e-1 shadows=yes>");
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].radius, t[0].intensity, t[0].color, t[0].pulse, t[0].shadows), (2.5, 1.5, [255, 255, 255], 0.5, Some(true)));
        assert!((t[0].size - 0.1).abs() < 1e-6);
        assert_eq!(parse_tags("<light>")[0], LightDef::default());
        assert!(parse_tags("<lightning radius=3>").is_empty(), "a word boundary after light");
        assert!(parse_tags("<light radius=3").is_empty(), "unclosed");
        assert_eq!(parse_tags("<light a=1><light radius=4>").len(), 2);
        assert_eq!(parse_tags("x <light offset=5> y")[0].offset, [5.0, 0.0]);
        assert_eq!(tag_color("#zz0010"), [0, 0, 16]);
        assert_eq!(ruby_f("-3.25abc"), -3.25);
        assert_eq!(ruby_f("abc"), 0.0);
        assert_eq!(ruby_f("7."), 7.0);
    }

    #[test]
    fn event_lights_from_tags_and_rules() {
        let mut d = doc();
        let comment = |code: i64, s: &str| {
            obj("RPG::EventCommand", vec![("@code", Value::Int(code)), ("@indent", Value::Int(0)), ("@parameters", Value::Array(vec![Value::Str(s.into())]))])
        };
        d.modify_event(1, None, |v| {
            if let Some(Value::Array(pages)) = v.ivar_mut("@pages") {
                pages[0].set_ivar("@list", Value::Array(vec![comment(108, "<light radius=2"), comment(408, " color=#ff0000>")]));
            }
        });
        crate::graphic::apply(&mut d, 2, 0, &crate::script::GraphicSpec { character_name: "!Flame".into(), character_index: 3, direction: 2, ..Default::default() });
        d.lights.lights.push(torch(1.0, 1.0));
        d.lights.graphics.push(core::GraphicLight { name: "!Flame".into(), index: None, light: LightDef { radius: 5.0, ..Default::default() } });
        d.lights.graphics.push(core::GraphicLight { name: "!Flame".into(), index: Some(1), light: LightDef::default() });
        let all = all(&d);
        assert_eq!(all.len(), 3, "{all:?}");
        assert_eq!(all[0].source, Source::File(0));
        assert_eq!(all[0].seed, seed_of("file:torch1"));
        assert_eq!(all[1].source, Source::Tag { event: 1, n: 0 });
        assert_eq!((all[1].light.radius, all[1].light.color, all[1].light.follow), (2.0, [255, 0, 0], Follow::Event(1)));
        assert_eq!(all[1].seed, seed_of("event:7:1:0"));
        assert_eq!(all[2].source, Source::Rule { event: 2, rule: 0 });
        assert_eq!((all[2].light.radius, all[2].light.follow), (5.0, Follow::Event(2)));
        // Positions: event tiles, the player spot, offsets.
        let scene = Scene { events: &d.map.events, player: [2.0, 0.0] };
        assert_eq!(scene.pos(&all[1].light), Some([16.0, 48.0]));
        let lantern = LightDef { follow: Follow::Player, offset: [0.0, -6.0], ..Default::default() };
        assert_eq!(scene.pos(&lantern), Some([80.0, 10.0]));
        assert_eq!(scene.pos(&LightDef { follow: Follow::Event(99), ..Default::default() }), None);
    }

    #[test]
    fn script_settings() {
        let mut l = LightDef::default();
        for (k, v) in [("radius", "5"), ("color", "#102030"), ("cone", "180,40"), ("shadows", "on"), ("follow", "3"), ("offset", "1,-2"), ("switch", "9"), ("flicker", "2")] {
            set_key(&mut l, k, v).unwrap();
        }
        assert_eq!((l.radius, l.color, l.shadows, l.follow, l.offset, l.switch, l.flicker), (5.0, [16, 32, 48], Some(true), Follow::Event(3), [1.0, -2.0], Some(9), 1.0));
        assert_eq!(l.cone, Some(Cone { direction: 180.0, spread: 40.0, softness: 15.0 }));
        set_key(&mut l, "cone", "none").unwrap();
        set_key(&mut l, "follow", "none").unwrap();
        assert_eq!((l.cone, l.follow), (None, Follow::None));
        for (k, v) in [("radius", "big"), ("color", "red"), ("shadows", "maybe"), ("follow", "cat"), ("colour", "#000000")] {
            assert!(set_key(&mut l, k, v).is_err(), "{k}={v}");
        }
    }

    #[test]
    fn script_settings_for_sources_windows_sky_and_map() {
        let mut l = LightDef::default();
        set_key(&mut l, "height", "2.5").unwrap();
        set_key(&mut l, "sprite", "!Flame").unwrap();
        assert_eq!((l.height, l.sprite.clone()), (2.5, Some(fixture("!Flame", 0, 2))), "! sheets animate by default");
        set_key(&mut l, "sprite", "Actor1,3,4,off").unwrap();
        assert_eq!(l.sprite, Some(Fixture { name: "Actor1".into(), index: 3, direction: 4, animate: false }));
        set_key(&mut l, "sprite", "none").unwrap();
        assert_eq!(l.sprite, None);
        for v in ["", "a,8", "a,0,3", "a,0,2,maybe", "a,0,2,on,x"] {
            assert!(set_key(&mut l, "sprite", v).is_err(), "sprite={v}");
        }

        let mut w = Preset::window(4.0, 2.0);
        assert_eq!((w.x, w.y, w.width, w.height, w.drop, w.length, w.style), (4.0, 2.0, 1.0, 1.0, 0.0, 5.0, WindowStyle::Arched));
        for (k, v) in [("id", "east"), ("width", "2"), ("height", "1.5"), ("style", "slit"), ("drop", "1"), ("length", "7"), ("direction", "450"), ("color", "#102030"), ("intensity", "0.5"), ("shadows", "off"), ("switch", "3")] {
            set_window_key(&mut w, k, v).unwrap();
        }
        assert_eq!((w.id.as_str(), w.width, w.height, w.style, w.drop, w.length), ("east", 2.0, 1.5, WindowStyle::Slit, 1.0, 7.0));
        assert_eq!((w.direction, w.color, w.intensity, w.shadows, w.switch), (Some(90.0), Some([16, 32, 48]), 0.5, Some(false), Some(3)));
        set_window_key(&mut w, "direction", "sky").unwrap();
        set_window_key(&mut w, "color", "sky").unwrap();
        set_window_key(&mut w, "shadows", "inherit").unwrap();
        set_window_key(&mut w, "switch", "none").unwrap();
        assert_eq!((w.direction, w.color, w.shadows, w.switch), (None, None, None, None));
        for (k, v) in [("style", "gothic"), ("length", "far"), ("colour", "#000000"), ("color", "blue"), ("shadows", "maybe")] {
            assert!(set_window_key(&mut w, k, v).is_err(), "{k}={v}");
        }

        let mut s = Sky::default();
        for (k, v) in [("color", "#ffffff"), ("intensity", "0.4"), ("direction", "-30"), ("outdoor", "on"), ("shadows", "off")] {
            set_sky_key(&mut s, k, v).unwrap();
        }
        assert_eq!(s, Sky { color: [255; 3], intensity: 0.4, direction: 330.0, outdoor: true, shadows: false });
        assert!(set_sky_key(&mut s, "outdoor", "sometimes").is_err());
        assert!(set_sky_key(&mut s, "height", "1").is_err());

        let mut f = LightFile::default();
        for (k, v) in [
            ("ambient", "#000000"), ("darkness", "2"), ("glow", "0.5"), ("shadows", "on"), ("occluders", "impassable"), ("shadow_length", "1"),
            ("bounce", "0.8"), ("bloom", "0"), ("relief", "0.6"), ("contact", "0.1"), ("exposure", "1.5"), ("saturation", "0.9"), ("contrast", "1.1"),
            ("character_shadows", "off"),
        ] {
            set_map_key(&mut f, k, v).unwrap();
        }
        assert_eq!((f.ambient, f.darkness, f.glow, f.shadows, f.occluders, f.shadow_length), ([0; 3], 1.0, 0.5, true, Occluders::Impassable, 1.0));
        assert_eq!((f.bounce, f.bloom, f.relief, f.contact, f.exposure, f.saturation, f.contrast, f.character_shadows), (0.8, 0.0, 0.6, 0.1, 1.5, 0.9, 1.1, false));
        reset_rendering(&mut f);
        let d = LightFile::default();
        assert_eq!((f.bounce, f.exposure, f.character_shadows, f.darkness), (d.bounce, d.exposure, d.character_shadows, 1.0), "only the rendering group");
        for (k, v) in [("occluders", "trees"), ("bounce", "x"), ("fog", "1")] {
            assert!(set_map_key(&mut f, k, v).is_err(), "{k}={v}");
        }
    }

    #[test]
    fn presets_follow_the_sources_rule() {
        let mut f = LightFile { glow: 0.9, ..Default::default() };
        Ambient::Sources.apply(&mut f);
        assert_eq!((f.ambient, f.darkness, f.glow), ([0, 0, 0], 1.0, 0.9), "black outside sources; glow untouched");
        Ambient::Clear.apply(&mut f);
        assert_eq!((f.ambient, f.darkness), (LightFile::default().ambient, 0.0));
        assert_eq!(Ambient::from_name("sources"), Some(Ambient::Sources));
        assert_eq!(Ambient::from_name("dungeon"), Some(Ambient::Sources));
        assert_eq!(Ambient::from_name("moonlight"), None);
        let mut s = Sky { outdoor: true, ..Default::default() };
        SkyPreset::Dusk.apply(&mut s);
        assert!(s.outdoor && s.intensity > 0.0 && s.color[0] > s.color[2], "warm, and still outdoors");
        SkyPreset::Night.apply(&mut s);
        assert!(s.intensity < 0.5 && s.color[2] > s.color[0], "dim and blue");
        SkyPreset::None.apply(&mut s);
        assert_eq!((s.intensity, s.outdoor), (0.0, false));
        for p in SkyPreset::ALL {
            assert_eq!(SkyPreset::from_name(p.name()), Some(p));
            assert_eq!(SkyPreset::from_name(p.label()), Some(p));
        }
        assert_eq!(SkyPreset::from_name("moonlit"), Some(SkyPreset::Night));
        assert_eq!(Preset::from_name("window"), Some(Preset::Window));
        assert!(Preset::Window.light().shaft.is_some(), "a window lets in a shaft, not a cone");
        let mut f = LightFile::default();
        assert_eq!(new_window_id(&f, "window"), "window1");
        f.windows.push(WindowDef { id: "window1".into(), ..Default::default() });
        assert_eq!(new_window_id(&f, "window"), "window2");
    }

    #[test]
    fn lights_need_a_visible_source() {
        let mut d = doc();
        let bare = torch(0.0, 1.0);
        assert!(!has_visible_source(&d, &bare), "a bare light at a plain event");
        assert!(has_visible_source(&d, &LightDef { sprite: Some(torch_flame()), ..bare.clone() }));
        assert!(has_visible_source(&d, &LightDef { follow: Follow::Player, ..bare.clone() }));
        // On an event showing a graphic a rule lights.
        crate::graphic::apply(&mut d, 1, 0, &crate::script::GraphicSpec { character_name: "!Flame".into(), character_index: 2, direction: 2, ..Default::default() });
        assert!(!has_visible_source(&d, &bare), "no rule for it yet");
        d.lights.graphics.push(core::GraphicLight { name: "!Flame".into(), index: Some(2), light: LightDef::default() });
        assert!(has_visible_source(&d, &bare));
        assert!(!has_visible_source(&d, &torch(3.0, 1.0)), "another tile");
    }
}
