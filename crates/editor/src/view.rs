//! Pan/zoom transform between screen points and map pixels, plus the pure
//! helpers the viewport uses for culling.

use rgx_tilemap::TileQuad;

pub const TILE: f32 = 32.0;
pub const MIN_ZOOM: f32 = 0.05;
pub const MAX_ZOOM: f32 = 16.0;

/// `screen = origin + pan + map * zoom`, where `origin` is the top-left of
/// the viewport rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub pan: [f32; 2],
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { pan: [0.0, 0.0], zoom: 1.0 }
    }
}

impl Camera {
    pub fn map_to_screen(&self, origin: [f32; 2], p: [f32; 2]) -> [f32; 2] {
        [origin[0] + self.pan[0] + p[0] * self.zoom, origin[1] + self.pan[1] + p[1] * self.zoom]
    }

    pub fn screen_to_map(&self, origin: [f32; 2], s: [f32; 2]) -> [f32; 2] {
        [(s[0] - origin[0] - self.pan[0]) / self.zoom, (s[1] - origin[1] - self.pan[1]) / self.zoom]
    }

    /// Tile under a screen point, or `None` outside a `w` x `h` tile map.
    pub fn screen_to_tile(&self, origin: [f32; 2], s: [f32; 2], w: usize, h: usize) -> Option<(usize, usize)> {
        let [mx, my] = self.screen_to_map(origin, s);
        let (tx, ty) = ((mx / TILE).floor(), (my / TILE).floor());
        if !(tx >= 0.0 && ty >= 0.0) || tx >= w as f32 || ty >= h as f32 {
            return None;
        }
        Some((tx as usize, ty as usize))
    }

    /// Multiplies the zoom by `factor`, keeping the map point under `anchor`
    /// (a screen point) fixed.
    pub fn zoom_about(&mut self, origin: [f32; 2], anchor: [f32; 2], factor: f32) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let before = self.screen_to_map(origin, anchor);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = [
            anchor[0] - origin[0] - before[0] * self.zoom,
            anchor[1] - origin[1] - before[1] * self.zoom,
        ];
    }

    /// Centres a `map_w` x `map_h` pixel map in a `view_w` x `view_h` area,
    /// as large as fits with a small margin.
    pub fn fit(view_w: f32, view_h: f32, map_w: f32, map_h: f32) -> Camera {
        if !(view_w > 0.0 && view_h > 0.0 && map_w > 0.0 && map_h > 0.0) {
            return Camera::default();
        }
        let zoom = ((view_w / map_w).min(view_h / map_h) * 0.95).clamp(MIN_ZOOM, MAX_ZOOM);
        Camera { pan: [(view_w - map_w * zoom) / 2.0, (view_h - map_h * zoom) / 2.0], zoom }
    }

    /// Range of tiles `[c0, c1) x [r0, r1)` visible in a `view_w` x `view_h`
    /// viewport, clamped to the map.
    pub fn visible_tiles(&self, view_w: f32, view_h: f32, w: usize, h: usize) -> [usize; 4] {
        let a = self.screen_to_map([0.0, 0.0], [0.0, 0.0]);
        let b = self.screen_to_map([0.0, 0.0], [view_w, view_h]);
        let clamp = |v: f32, max: usize| -> usize {
            if v.is_nan() || v <= 0.0 {
                0
            } else {
                (v as usize).min(max)
            }
        };
        [
            clamp((a[0] / TILE).floor(), w),
            clamp((b[0] / TILE).ceil(), w),
            clamp((a[1] / TILE).floor(), h),
            clamp((b[1] / TILE).ceil(), h),
        ]
    }
}

/// Keeps only quads lying inside the map's own pixel bounds. The tilemap
/// builder repeats the map in both directions; `ox, oy` is the map pixel the
/// quads' view space starts at.
pub fn retain_in_map(quads: &mut Vec<TileQuad>, ox: f32, oy: f32, map_w: f32, map_h: f32) {
    const EPS: f32 = 0.01;
    quads.retain(|q| {
        let [x, y, w, h] = q.dst;
        let (x, y) = (x + ox, y + oy);
        x >= -EPS && y >= -EPS && x + w <= map_w + EPS && y + h <= map_h + EPS
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_tilemap::{build, Layers, MapData};

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn screen_to_tile_under_pan_and_zoom() {
        let origin = [100.0, 50.0];
        let cam = Camera { pan: [10.0, -20.0], zoom: 2.0 };
        // Tile (3, 4) spans map px 96..128 x 128..160 => screen 302..366 x 286..350.
        assert_eq!(cam.screen_to_tile(origin, [302.0, 286.0], 10, 10), Some((3, 4)));
        assert_eq!(cam.screen_to_tile(origin, [365.9, 349.9], 10, 10), Some((3, 4)));
        assert_eq!(cam.screen_to_tile(origin, [366.0, 350.0], 10, 10), Some((4, 5)));
        // Left of / above the map, and past its far edge.
        assert_eq!(cam.screen_to_tile(origin, [109.0, 40.0], 10, 10), None);
        assert_eq!(cam.screen_to_tile(origin, [110.0 + 640.0, 40.0], 10, 10), None);
        // Round trip.
        let p = [123.4, 56.7];
        assert!(close(cam.map_to_screen(origin, cam.screen_to_map(origin, p)), p));
        // Fractional zoom.
        let cam = Camera { pan: [-33.0, 0.0], zoom: 0.25 };
        assert_eq!(cam.screen_to_tile([0.0, 0.0], [0.0, 7.9], 100, 100), Some((4, 0)));
    }

    #[test]
    fn zoom_keeps_anchor_fixed() {
        let origin = [5.0, 5.0];
        let mut cam = Camera { pan: [12.0, 34.0], zoom: 1.5 };
        let anchor = [200.0, 150.0];
        let before = cam.screen_to_map(origin, anchor);
        cam.zoom_about(origin, anchor, 1.7);
        assert!((cam.zoom - 2.55).abs() < 1e-5);
        assert!(close(cam.screen_to_map(origin, anchor), before));
        cam.zoom_about(origin, anchor, 1e9);
        assert_eq!(cam.zoom, MAX_ZOOM);
        assert!(close(cam.screen_to_map(origin, anchor), before));
        cam.zoom_about(origin, anchor, f32::NAN);
        assert_eq!(cam.zoom, MAX_ZOOM);
    }

    #[test]
    fn fit_and_visible_range() {
        let cam = Camera::fit(800.0, 600.0, 640.0, 960.0);
        assert!((cam.zoom - 0.625 * 0.95).abs() < 1e-5);
        assert!((cam.pan[1] - (600.0 - 960.0 * cam.zoom) / 2.0).abs() < 1e-3);
        let cam = Camera { pan: [-40.0, 0.0], zoom: 1.0 };
        assert_eq!(cam.visible_tiles(100.0, 1000.0, 20, 15), [1, 5, 0, 15]);
        let far = Camera { pan: [-1e6, 1e6], zoom: 1.0 };
        assert_eq!(far.visible_tiles(100.0, 100.0, 20, 15), [20, 20, 0, 0]);
    }

    #[test]
    fn wrapped_quads_are_dropped() {
        // 3x2 map, every tile on layer 0 set; view starts one tile before the
        // map and extends a tile past it on every side.
        let data = {
            let mut d = vec![0i16; 3 * 2 * 4];
            for v in d.iter_mut().take(6) {
                *v = 1536;
            }
            d
        };
        let map = MapData { xsize: 3, ysize: 2, zsize: 4, data: &data };
        let mut out = Layers::default();
        let (ox, oy) = (-32.0, -32.0);
        build(&map, &[], ox, oy, 5.0 * 32.0, 4.0 * 32.0, 0, &mut out);
        assert_eq!(out.ground.len(), 5 * 4, "builder wraps");
        retain_in_map(&mut out.ground, ox, oy, 96.0, 64.0);
        assert_eq!(out.ground.len(), 6);
        for q in &out.ground {
            let (x, y) = (q.dst[0] + ox, q.dst[1] + oy);
            assert!((0.0..96.0).contains(&x) && (0.0..64.0).contains(&y));
        }
        // Fractional origin: a partly visible tile at the map edge is kept.
        build(&map, &[], 10.5, 0.0, 64.0, 64.0, 0, &mut out);
        retain_in_map(&mut out.ground, 10.5, 0.0, 96.0, 64.0);
        assert_eq!(out.ground.len(), 6);
    }
}
