//! Mapping the fixed logical screen onto a window of any size.

/// RGSS3's default logical screen.
pub const LOGICAL: (u32, u32) = (544, 416);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Largest size that keeps the aspect ratio; bars fill the rest.
    Letterbox,
    /// Largest whole-number multiple that fits; sharpest for pixel art.
    Integer,
    /// Fill the window, ignoring aspect ratio.
    Stretch,
}

/// Where the logical screen is drawn inside a window, in window pixels.
pub fn fit(logical: (u32, u32), window: (u32, u32), mode: Fit) -> Rect {
    let (lw, lh) = (logical.0 as f32, logical.1 as f32);
    let (ww, wh) = (window.0 as f32, window.1 as f32);
    let scale = (ww / lw).min(wh / lh);
    let (w, h) = match mode {
        Fit::Stretch => (ww, wh),
        Fit::Letterbox => (lw * scale, lh * scale),
        Fit::Integer if scale >= 1.0 => (lw * scale.floor(), lh * scale.floor()),
        Fit::Integer => (lw * scale, lh * scale),
    };
    Rect { x: ((ww - w) / 2.0).floor(), y: ((wh - h) / 2.0).floor(), w, h }
}

/// The logical-screen point under a window pixel: the inverse of [`fit`].
/// `pos` is in the same physical pixels as `window` (winit's cursor
/// position and the surface size are both physical, so window DPI needs no
/// separate factor). Returns the point and whether it lies on the screen;
/// points on the bars outside it are clamped to the nearest edge.
pub fn unfit(logical: (u32, u32), window: (u32, u32), mode: Fit, pos: (f64, f64)) -> ((f32, f32), bool) {
    let r = fit(logical, window, mode);
    if r.w <= 0.0 || r.h <= 0.0 || !pos.0.is_finite() || !pos.1.is_finite() {
        return ((0.0, 0.0), false);
    }
    let (lw, lh) = (logical.0 as f32, logical.1 as f32);
    let x = (pos.0 as f32 - r.x) * lw / r.w;
    let y = (pos.1 as f32 - r.y) * lh / r.h;
    let inside = x >= 0.0 && y >= 0.0 && x < lw && y < lh;
    let clamp = |v: f32, max: f32| v.clamp(0.0, (max - 0.001).max(0.0));
    ((clamp(x, lw), clamp(y, lh)), inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn unfit_letterbox() {
        // 544x416 in 1920x1080: scale 1080/416, bars left and right.
        let r = fit(LOGICAL, (1920, 1080), Fit::Letterbox);
        let (p, inside) = unfit(LOGICAL, (1920, 1080), Fit::Letterbox, (r.x as f64, 0.0));
        assert!(inside && near(p, (0.0, 0.0)), "{p:?}");
        let (p, inside) = unfit(LOGICAL, (1920, 1080), Fit::Letterbox, (960.0, 540.0));
        // The bars are a whole number of pixels, so the centre is off by under one.
        assert!(inside && (p.0 - 272.0).abs() < 0.5 && (p.1 - 208.0).abs() < 0.01, "{p:?}");
        let (p, inside) = unfit(LOGICAL, (1920, 1080), Fit::Letterbox, (10.0, 540.0));
        assert!(!inside, "on the bar");
        assert!(near(p, (0.0, 208.0)), "clamped to the edge: {p:?}");
    }

    #[test]
    fn unfit_integer() {
        // 2x at (416, 124) in 1920x1080.
        let (p, inside) = unfit(LOGICAL, (1920, 1080), Fit::Integer, (416.0 + 2.0 * 100.5, 124.0 + 2.0 * 50.25));
        assert!(inside && near(p, (100.5, 50.25)), "{p:?}");
        let (_, inside) = unfit(LOGICAL, (1920, 1080), Fit::Integer, (416.0 + 1088.0, 500.0));
        assert!(!inside, "right edge is outside");
        let (p, inside) = unfit(LOGICAL, (1920, 1080), Fit::Integer, (416.0 + 1087.9, 124.0 + 831.9));
        assert!(inside && p.0 < 544.0 && p.1 < 416.0);
    }

    #[test]
    fn unfit_stretch() {
        let (p, inside) = unfit(LOGICAL, (1088, 1248), Fit::Stretch, (544.0, 624.0));
        assert!(inside && near(p, (272.0, 208.0)), "{p:?}");
        let (p, _) = unfit(LOGICAL, (1088, 1248), Fit::Stretch, (1088.0 / 4.0, 1248.0 / 4.0));
        assert!(near(p, (136.0, 104.0)), "x and y scale separately: {p:?}");
    }

    #[test]
    fn unfit_widescreen() {
        // Widescreen widens the logical screen to the window's shape, so the
        // whole window is game screen: 740x416 shown in 1920x1080.
        let wide = (740, 416);
        let r = fit(wide, (1920, 1080), Fit::Letterbox);
        assert!(r.x.abs() < 1.0, "no bars: {r:?}");
        let (p, inside) = unfit(wide, (1920, 1080), Fit::Letterbox, (1919.0, 1079.0));
        assert!(inside && p.0 > 739.0 && p.1 > 415.0, "{p:?}");
        let (p, _) = unfit(wide, (1920, 1080), Fit::Letterbox, (960.0, 540.0));
        assert!((p.0 - 370.0).abs() < 0.5 && (p.1 - 208.0).abs() < 0.5, "{p:?}");
    }

    #[test]
    fn unfit_round_trips_fit() {
        for mode in [Fit::Letterbox, Fit::Integer, Fit::Stretch] {
            for window in [(544, 416), (1280, 960), (2560, 1440), (800, 1200), (300, 200)] {
                let r = fit(LOGICAL, window, mode);
                for (lx, ly) in [(0.0f32, 0.0f32), (100.0, 300.0), (543.0, 415.0)] {
                    let px = r.x + lx * r.w / 544.0;
                    let py = r.y + ly * r.h / 416.0;
                    let (p, inside) = unfit(LOGICAL, window, mode, (px as f64, py as f64));
                    assert!(inside && near(p, (lx, ly)), "{mode:?} {window:?} {p:?}");
                }
            }
        }
    }

    #[test]
    fn unfit_degenerate() {
        assert_eq!(unfit(LOGICAL, (0, 0), Fit::Letterbox, (1.0, 1.0)), ((0.0, 0.0), false));
        assert!(!unfit(LOGICAL, (100, 100), Fit::Letterbox, (f64::NAN, 1.0)).1);
    }

    #[test]
    fn letterbox_1080p() {
        let r = fit(LOGICAL, (1920, 1080), Fit::Letterbox);
        assert_eq!(r.h, 1080.0);
        assert!((r.w - 1412.3).abs() < 0.1);
        assert_eq!(r.y, 0.0);
    }

    #[test]
    fn integer_1080p_is_2x() {
        let r = fit(LOGICAL, (1920, 1080), Fit::Integer);
        assert_eq!((r.w, r.h), (1088.0, 832.0));
        assert_eq!((r.x, r.y), (416.0, 124.0));
    }

    #[test]
    fn small_window_still_fits() {
        let r = fit(LOGICAL, (272, 300), Fit::Integer);
        assert_eq!((r.w, r.h), (272.0, 208.0));
    }
}
