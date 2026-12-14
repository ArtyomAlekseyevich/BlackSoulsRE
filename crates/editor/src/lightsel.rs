//! The Lights tool's selection: any number of lights and windows, one of
//! them primary (its handles show and the Details panel starts from it),
//! and the parts of editing many at once that need no UI: which settings
//! differ among them, setting one on all, moving them together, and which
//! fall inside a marquee.

use crate::lights::TILE;
use rgx_core::lights::{Follow, LightDef, LightFile, WindowDef};
use std::collections::BTreeSet;

/// One selectable thing of the Lights tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sel {
    /// Index into the map's `[[light]]` list.
    Light(usize),
    /// Index into the map's windows.
    Window(usize),
}

/// What the Lights tool has selected: a primary item and any others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    primary: Option<Sel>,
    /// The rest, in the order they were added (never holds the primary).
    more: Vec<Sel>,
}

impl Selection {
    pub fn primary(&self) -> Option<Sel> {
        self.primary
    }

    pub fn is_empty(&self) -> bool {
        self.primary.is_none()
    }

    pub fn len(&self) -> usize {
        self.primary.map_or(0, |_| 1 + self.more.len())
    }

    pub fn contains(&self, s: Sel) -> bool {
        self.primary == Some(s) || self.more.contains(&s)
    }

    /// The primary first, then the rest.
    pub fn iter(&self) -> impl Iterator<Item = Sel> + '_ {
        self.primary.into_iter().chain(self.more.iter().copied())
    }

    /// Only `s` (nothing for `None`).
    pub fn set(&mut self, s: Option<Sel>) {
        self.primary = s;
        self.more.clear();
    }

    pub fn clear(&mut self) {
        self.set(None);
    }

    /// Ctrl/Shift+click: takes `s` out of the selection, or adds it as the
    /// primary.
    pub fn toggle(&mut self, s: Sel) {
        if self.primary == Some(s) {
            self.primary = self.more.pop();
        } else if let Some(k) = self.more.iter().position(|&m| m == s) {
            self.more.remove(k);
        } else {
            self.focus(s);
        }
    }

    /// Makes `s` the primary, keeping (or adding to) the rest.
    pub fn focus(&mut self, s: Sel) {
        if self.primary == Some(s) {
            return;
        }
        self.more.retain(|&m| m != s);
        if let Some(p) = self.primary.replace(s) {
            self.more.push(p);
        }
    }

    /// Adds `s`, which becomes the primary only when nothing was selected.
    pub fn add(&mut self, s: Sel) {
        match self.primary {
            None => self.primary = Some(s),
            Some(p) if p != s && !self.more.contains(&s) => self.more.push(s),
            _ => {}
        }
    }

    /// Selects exactly `items` (the first as the primary).
    pub fn set_all(&mut self, items: impl IntoIterator<Item = Sel>) {
        self.clear();
        for s in items {
            self.add(s);
        }
    }

    /// Selected light indices, in file order.
    pub fn lights(&self) -> Vec<usize> {
        let set: BTreeSet<usize> = self.iter().filter_map(|s| if let Sel::Light(i) = s { Some(i) } else { None }).collect();
        set.into_iter().collect()
    }

    /// Selected window indices, in file order.
    pub fn windows(&self) -> Vec<usize> {
        let set: BTreeSet<usize> = self.iter().filter_map(|s| if let Sel::Window(i) = s { Some(i) } else { None }).collect();
        set.into_iter().collect()
    }

    /// Drops items that no longer name a light or window of a file with
    /// `lights` lights and `windows` windows; a dropped primary passes to
    /// the most recently added of the rest.
    pub fn retain_valid(&mut self, lights: usize, windows: usize) {
        let ok = |s: &Sel| match *s {
            Sel::Light(i) => i < lights,
            Sel::Window(i) => i < windows,
        };
        self.more.retain(ok);
        if !self.primary.as_ref().is_some_and(ok) {
            self.primary = self.more.pop();
        }
    }
}

/// The light settings the Details panel edits for several lights at once,
/// by the key its widgets report changes under.
pub const LIGHT_KEYS: &[&str] = &[
    "follow", "offset-x", "offset-y", "color", "radius", "intensity", "height", "falloff", "flicker", "pulse",
    "pulse_period", "cone", "cone-direction", "cone-spread", "cone-softness", "shadows", "size", "switch",
    "sprite", "sprite-index", "sprite-dir", "sprite-animate",
];

/// The window settings edited for several windows at once.
pub const WINDOW_KEYS: &[&str] = &[
    "width", "height", "style", "drop", "length", "direction", "color", "intensity", "shadows", "switch",
];

/// Whether light setting `key` differs between `a` and `b`. Parts of a
/// cone or sprite only count when both have one.
fn light_differs(key: &str, a: &LightDef, b: &LightDef) -> bool {
    let cones = a.cone.zip(b.cone);
    let sprites = a.sprite.as_ref().zip(b.sprite.as_ref());
    match key {
        "follow" => a.follow != b.follow,
        "offset-x" => a.offset[0] != b.offset[0],
        "offset-y" => a.offset[1] != b.offset[1],
        "color" => a.color != b.color,
        "radius" => a.radius != b.radius,
        "intensity" => a.intensity != b.intensity,
        "height" => a.height != b.height,
        "falloff" => a.falloff != b.falloff,
        "flicker" => a.flicker != b.flicker,
        "pulse" => a.pulse != b.pulse,
        "pulse_period" => a.pulse_period != b.pulse_period,
        "cone" => a.cone.is_some() != b.cone.is_some(),
        "cone-direction" => cones.is_some_and(|(x, y)| x.direction != y.direction),
        "cone-spread" => cones.is_some_and(|(x, y)| x.spread != y.spread),
        "cone-softness" => cones.is_some_and(|(x, y)| x.softness != y.softness),
        "shadows" => a.shadows != b.shadows,
        "size" => a.size != b.size,
        "switch" => a.switch != b.switch,
        "sprite" => a.sprite.as_ref().map(|s| (&s.name, s.index)) != b.sprite.as_ref().map(|s| (&s.name, s.index)),
        "sprite-index" => sprites.is_some_and(|(x, y)| x.index != y.index),
        "sprite-dir" => sprites.is_some_and(|(x, y)| x.direction != y.direction),
        "sprite-animate" => sprites.is_some_and(|(x, y)| x.animate != y.animate),
        _ => false,
    }
}

/// The settings whose values differ among `lights` (shown as mixed).
pub fn mixed_light_keys(lights: &[&LightDef]) -> BTreeSet<&'static str> {
    let Some((first, rest)) = lights.split_first() else { return BTreeSet::new() };
    LIGHT_KEYS.iter().copied().filter(|k| rest.iter().any(|l| light_differs(k, first, l))).collect()
}

/// Sets light setting `key` of `to` to what it is in `from`. A cone's or
/// sprite's parts are only set on lights that have one.
pub fn copy_light_key(key: &str, from: &LightDef, to: &mut LightDef) {
    match key {
        "follow" => to.follow = from.follow,
        "offset-x" => to.offset[0] = from.offset[0],
        "offset-y" => to.offset[1] = from.offset[1],
        "pos" => {
            to.x = from.x;
            to.y = from.y;
        }
        "color" => to.color = from.color,
        "radius" => to.radius = from.radius,
        "intensity" => to.intensity = from.intensity,
        "height" => to.height = from.height,
        "falloff" => to.falloff = from.falloff,
        "flicker" => to.flicker = from.flicker,
        "pulse" => to.pulse = from.pulse,
        "pulse_period" => to.pulse_period = from.pulse_period,
        "cone" => to.cone = from.cone,
        "cone-direction" | "cone-spread" | "cone-softness" => {
            if let (Some(t), Some(f)) = (&mut to.cone, from.cone) {
                match key {
                    "cone-direction" => t.direction = f.direction,
                    "cone-spread" => t.spread = f.spread,
                    _ => t.softness = f.softness,
                }
            }
        }
        "shadows" => to.shadows = from.shadows,
        "size" => to.size = from.size,
        "switch" | "switch-id" => to.switch = from.switch,
        "sprite" => to.sprite = from.sprite.clone(),
        "sprite-index" | "sprite-dir" | "sprite-animate" => {
            if let (Some(t), Some(f)) = (&mut to.sprite, &from.sprite) {
                match key {
                    "sprite-index" => t.index = f.index,
                    "sprite-dir" => t.direction = f.direction,
                    _ => t.animate = f.animate,
                }
            }
        }
        _ => {}
    }
}

/// Copies setting `key` of light `from` to every light in `to`.
pub fn apply_light_key(f: &mut LightFile, from: usize, to: &[usize], key: &str) {
    let Some(src) = f.lights.get(from).cloned() else { return };
    for &i in to {
        if let Some(l) = f.lights.get_mut(i).filter(|_| i != from) {
            copy_light_key(key, &src, l);
        }
    }
}

fn window_differs(key: &str, a: &WindowDef, b: &WindowDef) -> bool {
    match key {
        "width" => a.width != b.width,
        "height" => a.height != b.height,
        "style" => a.style != b.style,
        "drop" => a.drop != b.drop,
        "length" => a.length != b.length,
        "direction" => a.direction != b.direction,
        "color" => a.color != b.color,
        "intensity" => a.intensity != b.intensity,
        "shadows" => a.shadows != b.shadows,
        "switch" => a.switch != b.switch,
        _ => false,
    }
}

/// The settings whose values differ among `windows`.
pub fn mixed_window_keys(windows: &[&WindowDef]) -> BTreeSet<&'static str> {
    let Some((first, rest)) = windows.split_first() else { return BTreeSet::new() };
    WINDOW_KEYS.iter().copied().filter(|k| rest.iter().any(|w| window_differs(k, first, w))).collect()
}

pub fn copy_window_key(key: &str, from: &WindowDef, to: &mut WindowDef) {
    match key {
        "width" => to.width = from.width,
        "height" => to.height = from.height,
        "pos" => {
            to.x = from.x;
            to.y = from.y;
        }
        "style" => to.style = from.style,
        "drop" => to.drop = from.drop,
        "length" => to.length = from.length,
        "direction" | "direction-own" => to.direction = from.direction,
        "color" | "color-own" => to.color = from.color,
        "intensity" => to.intensity = from.intensity,
        "shadows" => to.shadows = from.shadows,
        "switch" | "switch-id" => to.switch = from.switch,
        _ => {}
    }
}

/// Copies setting `key` of window `from` to every window in `to`.
pub fn apply_window_key(f: &mut LightFile, from: usize, to: &[usize], key: &str) {
    let Some(src) = f.windows.get(from).cloned() else { return };
    for &i in to {
        if let Some(w) = f.windows.get_mut(i).filter(|_| i != from) {
            copy_window_key(key, &src, w);
        }
    }
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// How far (map pixels) item `s` moved from `before` to `after`.
pub fn moved_by(before: &LightFile, after: &LightFile, s: Sel) -> Option<[f32; 2]> {
    match s {
        Sel::Light(i) => {
            let (a, b) = (before.lights.get(i)?, after.lights.get(i)?);
            Some([(b.x - a.x) * TILE + b.offset[0] - a.offset[0], (b.y - a.y) * TILE + b.offset[1] - a.offset[1]])
        }
        Sel::Window(i) => {
            let (a, b) = (before.windows.get(i)?, after.windows.get(i)?);
            Some([(b.x - a.x) * TILE, (b.y - a.y) * TILE])
        }
    }
}

/// Moves each of `items` in `f` to where it was in `from` plus `d` map
/// pixels: fixed lights and windows by their tile position, lights that
/// follow something by their offset from it.
pub fn offset_items(f: &mut LightFile, from: &LightFile, items: &[Sel], d: [f32; 2]) {
    for &s in items {
        match s {
            Sel::Light(i) => {
                let (Some(l), Some(o)) = (f.lights.get_mut(i), from.lights.get(i)) else { continue };
                if o.follow == Follow::None {
                    l.x = round2(o.x + d[0] / TILE);
                    l.y = round2(o.y + d[1] / TILE);
                } else {
                    l.offset = [(o.offset[0] + d[0]).round(), (o.offset[1] + d[1]).round()];
                }
            }
            Sel::Window(i) => {
                let (Some(w), Some(o)) = (f.windows.get_mut(i), from.windows.get(i)) else { continue };
                w.x = round2(o.x + d[0] / TILE);
                w.y = round2(o.y + d[1] / TILE);
            }
        }
    }
}

/// A rectangle from two corners, as `[x0, y0, x1, y1]` with x0 <= x1, y0 <= y1.
pub fn rect_of(a: [f32; 2], b: [f32; 2]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// What a marquee `r` (map pixels) takes in: lights whose position is
/// inside it (`None` for lights not shown) and windows whose rectangle on
/// the wall overlaps it.
pub fn marquee_hits(r: [f32; 4], lights: &[Option<[f32; 2]>], windows: &[[f32; 4]]) -> Vec<Sel> {
    let inside = |p: [f32; 2]| (r[0]..=r[2]).contains(&p[0]) && (r[1]..=r[3]).contains(&p[1]);
    let overlaps = |w: &[f32; 4]| w[0] <= r[2] && w[2] >= r[0] && w[1] <= r[3] && w[3] >= r[1];
    let l = lights.iter().enumerate().filter(|(_, p)| p.is_some_and(inside)).map(|(i, _)| Sel::Light(i));
    let w = windows.iter().enumerate().filter(|(_, w)| overlaps(w)).map(|(i, _)| Sel::Window(i));
    l.chain(w).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_core::lights::{Cone, Fixture};

    #[test]
    fn toggling_adding_and_the_primary() {
        let mut s = Selection::default();
        assert!(s.is_empty());
        s.set(Some(Sel::Light(2)));
        assert_eq!((s.len(), s.primary()), (1, Some(Sel::Light(2))));
        // Ctrl/Shift+click adds as the primary, again takes it out.
        s.toggle(Sel::Light(0));
        s.toggle(Sel::Window(1));
        assert_eq!((s.len(), s.primary()), (3, Some(Sel::Window(1))));
        assert_eq!(s.iter().collect::<Vec<_>>(), [Sel::Window(1), Sel::Light(2), Sel::Light(0)]);
        assert_eq!((s.lights(), s.windows()), (vec![0, 2], vec![1]));
        s.toggle(Sel::Light(2));
        assert!(!s.contains(Sel::Light(2)) && s.contains(Sel::Light(0)));
        // Taking out the primary passes it to the last added.
        s.toggle(Sel::Window(1));
        assert_eq!((s.len(), s.primary()), (1, Some(Sel::Light(0))));
        s.toggle(Sel::Light(0));
        assert!(s.is_empty());
        // Add keeps the primary; focus changes it without dropping anything.
        s.add(Sel::Light(4));
        s.add(Sel::Light(5));
        s.add(Sel::Light(4));
        assert_eq!((s.len(), s.primary()), (2, Some(Sel::Light(4))));
        s.focus(Sel::Light(5));
        assert_eq!((s.len(), s.primary()), (2, Some(Sel::Light(5))));
        s.set_all([Sel::Window(0), Sel::Window(0), Sel::Light(1)]);
        assert_eq!((s.len(), s.primary()), (2, Some(Sel::Window(0))));
        // After an undo shortened the lists.
        s.set_all([Sel::Light(3), Sel::Light(1), Sel::Window(2)]);
        s.retain_valid(2, 5);
        assert_eq!(s.iter().collect::<Vec<_>>(), [Sel::Window(2), Sel::Light(1)]);
        s.retain_valid(0, 0);
        assert!(s.is_empty());
    }

    fn light(radius: f32, color: [u8; 3]) -> LightDef {
        LightDef { radius, color, ..Default::default() }
    }

    #[test]
    fn mixed_settings_and_setting_one_on_all() {
        let a = LightDef { cone: Some(Cone { direction: 90.0, spread: 60.0, softness: 15.0 }), ..light(3.0, [255, 0, 0]) };
        let b = light(3.0, [0, 255, 0]);
        let c = LightDef { cone: Some(Cone { direction: 90.0, spread: 30.0, softness: 15.0 }), ..light(5.0, [255, 0, 0]) };
        let mixed = mixed_light_keys(&[&a, &b, &c]);
        assert_eq!(mixed.into_iter().collect::<Vec<_>>(), ["color", "cone", "cone-spread", "radius"]);
        assert!(mixed_light_keys(&[&a]).is_empty());
        let mut f = LightFile { lights: vec![a, b, c], ..Default::default() };
        f.lights[0].radius = 7.5;
        apply_light_key(&mut f, 0, &[0, 1, 2], "radius");
        assert!(f.lights.iter().all(|l| l.radius == 7.5));
        assert_eq!(f.lights[1].color, [0, 255, 0], "only the changed setting is copied");
        // A cone's parts reach only lights with a cone.
        f.lights[0].cone.as_mut().unwrap().direction = 180.0;
        apply_light_key(&mut f, 0, &[1, 2], "cone-direction");
        assert_eq!((f.lights[1].cone, f.lights[2].cone.unwrap().direction, f.lights[2].cone.unwrap().spread), (None, 180.0, 30.0));
        // Sprites likewise; setting the sprite itself reaches all.
        f.lights[0].sprite = Some(Fixture { name: "!Flame".into(), index: 1, direction: 2, animate: true });
        apply_light_key(&mut f, 0, &[1, 2], "sprite-index");
        assert_eq!(f.lights[1].sprite, None);
        apply_light_key(&mut f, 0, &[1, 2], "sprite");
        assert!(f.lights.iter().all(|l| l.sprite.as_ref().is_some_and(|s| s.name == "!Flame")));
        let w1 = WindowDef { width: 2.0, ..Default::default() };
        let w2 = WindowDef { width: 1.0, direction: Some(60.0), ..Default::default() };
        assert_eq!(mixed_window_keys(&[&w1, &w2]).into_iter().collect::<Vec<_>>(), ["direction", "width"]);
        let mut f = LightFile { windows: vec![w1, w2], ..Default::default() };
        apply_window_key(&mut f, 1, &[0, 1], "direction");
        assert_eq!((f.windows[0].direction, f.windows[0].width), (Some(60.0), 2.0));
    }

    #[test]
    fn moving_together_and_marquee() {
        let fixed = LightDef { x: 1.0, y: 2.0, ..Default::default() };
        let follows = LightDef { follow: Follow::Player, offset: [0.0, -6.0], ..Default::default() };
        let win = WindowDef { x: 3.0, y: 1.0, ..Default::default() };
        let from = LightFile { lights: vec![fixed, follows], windows: vec![win], ..Default::default() };
        let mut after = from.clone();
        after.lights[0].x = 2.5;
        let d = moved_by(&from, &after, Sel::Light(0)).unwrap();
        assert_eq!(d, [48.0, 0.0]);
        offset_items(&mut after, &from, &[Sel::Light(1), Sel::Window(0)], d);
        assert_eq!(after.lights[1].offset, [48.0, -6.0], "followers move their offset");
        assert_eq!((after.windows[0].x, after.windows[0].y), (4.5, 1.0));
        assert_eq!(moved_by(&from, &after, Sel::Window(0)), Some([48.0, 0.0]));

        assert_eq!(rect_of([10.0, 50.0], [0.0, 20.0]), [0.0, 20.0, 10.0, 50.0]);
        let r = rect_of([0.0, 0.0], [100.0, 64.0]);
        let lights = [Some([50.0, 30.0]), Some([150.0, 30.0]), None, Some([100.0, 64.0])];
        let windows = [[90.0, 0.0, 130.0, 32.0], [200.0, 0.0, 232.0, 32.0]];
        assert_eq!(marquee_hits(r, &lights, &windows), [Sel::Light(0), Sel::Light(3), Sel::Window(0)]);
        assert!(marquee_hits([0.0, 0.0, 1.0, 1.0], &lights, &windows).is_empty());
    }
}
