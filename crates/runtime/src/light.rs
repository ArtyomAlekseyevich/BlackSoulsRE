//! Script-facing helpers for `RGX::Lights` (prelude `light.rb`): reading
//! light files, merging wall tiles into shadow rectangles and the pixels of
//! the windows the engine draws. The file format itself lives in
//! `rgx_core::lights`, where an editor can use it too.

use magnus::{function, prelude::*, Error, RArray, RHash, RModule, RString, Ruby};
use rgx_core::lights::{self, Follow, WindowStyle};
use rgx_core::windowart;

/// Pixels per tile.
const TILE: f32 = 32.0;
/// Largest side of a drawn window in pixels.
const MAX_ART: u32 = 1024;

fn color(ruby: &Ruby, c: [u8; 3]) -> RArray {
    ruby.ary_from_iter(c.iter().map(|&v| v as i64))
}

/// One light's settings as a hash with string keys.
fn light_hash(ruby: &Ruby, l: &lights::LightDef) -> Result<RHash, Error> {
    let h: RHash = ruby.hash_new();
    h.aset("id", l.id.as_str())?;
    h.aset("x", l.x as f64)?;
    h.aset("y", l.y as f64)?;
    h.aset("radius", l.radius as f64)?;
    h.aset("color", color(ruby, l.color))?;
    h.aset("intensity", l.intensity as f64)?;
    h.aset("falloff", l.falloff as f64)?;
    h.aset("flicker", l.flicker as f64)?;
    h.aset("pulse", l.pulse as f64)?;
    h.aset("pulse_period", l.pulse_period as f64)?;
    h.aset("size", l.size as f64)?;
    if let Some(c) = l.cone {
        h.aset("cone", ruby.ary_from_iter([c.direction as f64, c.spread as f64, c.softness as f64]))?;
    }
    if let Some(b) = l.shadows {
        h.aset("shadows", b)?;
    }
    match l.follow {
        Follow::None => {}
        Follow::Player => h.aset("follow", "player")?,
        Follow::Event(id) => h.aset("follow", id as i64)?,
    }
    h.aset("offset", ruby.ary_from_iter(l.offset.iter().map(|&v| v as f64)))?;
    if let Some(s) = l.switch {
        h.aset("switch", s as i64)?;
    }
    h.aset("height", l.height as f64)?;
    if let Some(s) = l.shaft {
        // In the renderer's units: half the opening's width, the pane's
        // height and its rise above the sill in pixels, and the spread.
        let v = [s.width * TILE / 2.0, s.glass * TILE, s.rise * TILE, s.spread];
        h.aset("shaft", ruby.ary_from_iter(v.iter().map(|&v| v as f64)))?;
    }
    if let Some(f) = &l.sprite {
        let s = ruby.hash_new();
        s.aset("name", f.name.as_str())?;
        s.aset("index", f.index as i64)?;
        s.aset("direction", f.direction as i64)?;
        s.aset("animate", f.animate)?;
        h.aset("sprite", s)?;
    }
    Ok(h)
}

/// A window as the script needs it: where to draw it (map pixels of its
/// top-left corner, size in pixels, style name unless nothing is drawn) and
/// the light falling through it under `sky`, unless that is dark.
fn window_hash(ruby: &Ruby, w: &lights::WindowDef, sky: &lights::Sky) -> Result<RHash, Error> {
    let h: RHash = ruby.hash_new();
    h.aset("id", w.id.as_str())?;
    if w.style != WindowStyle::None {
        h.aset("style", w.style.name())?;
    }
    h.aset("px", (w.x * TILE) as f64)?;
    h.aset("py", ((w.y - w.height + 1.0) * TILE) as f64)?;
    h.aset("pw", art_side(w.width) as i64)?;
    h.aset("ph", art_side(w.height) as i64)?;
    if let Some(s) = w.switch {
        h.aset("switch", s as i64)?;
    }
    let light = w.light(sky);
    if light.intensity > 0.0 {
        h.aset("light", light_hash(ruby, &light)?)?;
    }
    Ok(h)
}

/// A window's side in pixels from its size in tiles.
fn art_side(tiles: f32) -> u32 {
    ((tiles * TILE).round().max(1.0) as u32).min(MAX_ART)
}

/// Parses a light file into `[settings, lights, problems, graphics, windows]`:
/// a hash, lists of hashes with string keys, and a list of messages. Raises
/// on text that is not TOML.
fn light_file(ruby: &Ruby, text: RString) -> Result<RArray, Error> {
    let text = text.to_string()?;
    let (f, problems) = lights::parse(&text).map_err(|e| Error::new(ruby.exception_arg_error(), e))?;
    let settings = ruby.hash_new();
    settings.aset("ambient", color(ruby, f.ambient))?;
    settings.aset("darkness", f.darkness as f64)?;
    settings.aset("glow", f.glow as f64)?;
    settings.aset("shadows", f.shadows)?;
    settings.aset("occluders", f.occluders.name())?;
    settings.aset("shadow_length", f.shadow_length as f64)?;
    for (key, v) in [
        ("bounce", f.bounce),
        ("bloom", f.bloom),
        ("relief", f.relief),
        ("contact", f.contact),
        ("exposure", f.exposure),
        ("saturation", f.saturation),
        ("contrast", f.contrast),
    ] {
        settings.aset(key, v as f64)?;
    }
    settings.aset("character_shadows", f.character_shadows)?;
    settings.aset("keep_overlays", f.keep_overlays)?;
    let sky = ruby.hash_new();
    sky.aset("color", color(ruby, f.sky.color))?;
    sky.aset("intensity", f.sky.intensity as f64)?;
    sky.aset("direction", f.sky.direction as f64)?;
    sky.aset("outdoor", f.sky.outdoor)?;
    sky.aset("shadows", f.sky.shadows)?;
    settings.aset("sky", sky)?;
    let a = f.ambience.resolve(&f.sky);
    let amb = ruby.hash_new();
    amb.aset("wind", a.wind as f64)?;
    amb.aset("blend_ground", a.blend_ground)?;
    amb.aset("clouds", a.clouds as f64)?;
    amb.aset(
        "motes",
        match a.motes {
            lights::Motes::Pollen => 1,
            lights::Motes::Fireflies => 2,
            _ => 0,
        },
    )?;
    amb.aset("water", a.water)?;
    amb.aset("leaves", a.leaves as f64)?;
    settings.aset("ambience", amb)?;
    if f.fog.on() {
        let fog = ruby.hash_new();
        fog.aset("density", f.fog.density as f64)?;
        fog.aset("color", color(ruby, f.fog.color))?;
        fog.aset("scale", f.fog.scale as f64)?;
        fog.aset("speed", f.fog.speed as f64)?;
        fog.aset("height", f.fog.height as f64)?;
        fog.aset("glow", f.fog.glow as f64)?;
        settings.aset("fog", fog)?;
    }
    let list = ruby.ary_new();
    for l in &f.lights {
        list.push(light_hash(ruby, l)?)?;
    }
    let graphics = ruby.ary_new();
    for g in &f.graphics {
        let h = light_hash(ruby, &g.light)?;
        h.aset("name", g.name.as_str())?;
        if let Some(n) = g.index {
            h.aset("index", n as i64)?;
        }
        graphics.push(h)?;
    }
    let out = ruby.ary_new();
    out.push(settings)?;
    out.push(list)?;
    out.push(ruby.ary_from_iter(problems))?;
    out.push(graphics)?;
    let windows = ruby.ary_new();
    for w in &f.windows {
        windows.push(window_hash(ruby, w, &f.sky)?)?;
    }
    out.push(windows)?;
    Ok(out)
}

/// The picture of a window in `style`, `w` x `h` pixels, or with `glow` the
/// mask of its glass, as horizontal runs of one colour flattened to x, y,
/// length, colour (0xRRGGBBAA). Fully transparent pixels are left out.
/// Empty for an unknown style.
fn light_window_art(style: String, w: u32, h: u32, glow: bool) -> Vec<u32> {
    let Some(style) = WindowStyle::from_name(&style) else { return Vec::new() };
    let (w, h) = (w.clamp(1, MAX_ART), h.clamp(1, MAX_ART));
    let pixels = if glow { windowart::glow(style, w, h) } else { windowart::render(style, w, h) };
    let mut runs = Vec::new();
    for (y, row) in pixels.chunks_exact(w as usize * 4).enumerate().take(h as usize) {
        let mut x = 0;
        while x < w as usize {
            let c = &row[x * 4..x * 4 + 4];
            let start = x;
            while x < w as usize && &row[x * 4..x * 4 + 4] == c {
                x += 1;
            }
            if c[3] != 0 {
                runs.extend([start as u32, y as u32, (x - start) as u32, u32::from_be_bytes([c[0], c[1], c[2], c[3]])]);
            }
        }
    }
    runs
}

/// `packed` holds one byte per cell, row-major, non-zero where a tile casts
/// shadows. Returns the covering rectangles flattened as x, y, w, h in tiles.
fn light_rects(width: usize, height: usize, packed: RString) -> Vec<u32> {
    // Safety: the bytes are copied out before any Ruby code can run.
    let cells: Vec<bool> = unsafe { packed.as_slice() }.iter().map(|&b| b != 0).collect();
    if cells.len() < width * height {
        return Vec::new();
    }
    lights::cover_rects(width, height, &cells).into_iter().flatten().collect()
}

fn light_seed(name: String) -> u64 {
    // Kept within what a Ruby float holds exactly, as it is sent as one.
    lights::seed(&name) & 0xf_ffff_ffff_ffff
}

fn light_flicker(seed: u64, frame: u64, amount: f64) -> f64 {
    lights::flicker(seed, frame, amount as f32) as f64
}

fn light_pulse(frame: u64, amount: f64, period: f64) -> f64 {
    lights::pulse(frame, amount as f32, period as f32) as f64
}

pub fn define(_ruby: &Ruby, m: RModule) -> Result<(), Error> {
    m.define_singleton_method("light_seed", function!(light_seed, 1))?;
    m.define_singleton_method("light_flicker", function!(light_flicker, 3))?;
    m.define_singleton_method("light_pulse", function!(light_pulse, 3))?;
    m.define_singleton_method("light_file", function!(light_file, 1))?;
    m.define_singleton_method("light_rects", function!(light_rects, 3))?;
    m.define_singleton_method("light_window_art", function!(light_window_art, 4))?;
    Ok(())
}
