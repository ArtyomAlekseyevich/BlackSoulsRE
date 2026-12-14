//! CPU-side RGBA bitmaps with RGSS3-style pixel operations and text drawing.

mod font;

pub use font::{FontStyle, Fonts};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Rgba {
        Rgba { r, g, b, a }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> IRect {
        IRect { x, y, w, h }
    }

    /// Every field multiplied by `s` (saturating), e.g. logical to stored pixels.
    pub fn scaled(&self, s: i32) -> IRect {
        IRect::new(self.x.saturating_mul(s), self.y.saturating_mul(s), self.w.saturating_mul(s), self.h.saturating_mul(s))
    }

    /// Intersection, or None when empty (including non-positive input sizes).
    pub fn intersect(&self, o: &IRect) -> Option<IRect> {
        if self.w <= 0 || self.h <= 0 || o.w <= 0 || o.h <= 0 {
            return None;
        }
        // i64 so huge rects near i32::MAX cannot overflow.
        let x0 = (self.x as i64).max(o.x as i64);
        let y0 = (self.y as i64).max(o.y as i64);
        let x1 = (self.x as i64 + self.w as i64).min(o.x as i64 + o.w as i64);
        let y1 = (self.y as i64 + self.h as i64).min(o.y as i64 + o.h as i64);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(IRect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
    }
}

/// Straight (non-premultiplied) RGBA8, row-major, top-left origin.
#[derive(Clone)]
pub struct Bitmap {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl std::fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bitmap({}x{})", self.width, self.height)
    }
}

/// "Over" composite of a straight-alpha source with effective alpha `sa` onto `dst`.
#[inline]
fn blend_px(dst: &mut [u8], r: u8, g: u8, b: u8, sa: u32) {
    if sa == 0 {
        return;
    }
    let da = dst[3] as u32;
    if sa >= 255 || da == 0 {
        dst[0] = r;
        dst[1] = g;
        dst[2] = b;
        dst[3] = sa.min(255) as u8;
        return;
    }
    // Everything kept scaled by 255 to stay in integers.
    let inv = da * (255 - sa);
    let oa = sa * 255 + inv;
    let half = oa / 2;
    dst[0] = ((r as u32 * sa * 255 + dst[0] as u32 * inv + half) / oa) as u8;
    dst[1] = ((g as u32 * sa * 255 + dst[1] as u32 * inv + half) / oa) as u8;
    dst[2] = ((b as u32 * sa * 255 + dst[2] as u32 * inv + half) / oa) as u8;
    dst[3] = ((oa + 127) / 255) as u8;
}

#[inline]
fn mul255(a: u32, b: u32) -> u32 {
    (a * b + 127) / 255
}

#[inline]
fn round_u8(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

impl Bitmap {
    pub fn new(width: u32, height: u32) -> Bitmap {
        Bitmap { width, height, data: vec![0; width as usize * height as usize * 4] }
    }

    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Bitmap {
        assert_eq!(
            data.len(),
            width as usize * height as usize * 4,
            "Bitmap::from_rgba: data length does not match {width}x{height}"
        );
        Bitmap { width, height, data }
    }

    pub fn decode(bytes: &[u8]) -> Result<Bitmap, String> {
        let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
        let (w, h) = img.dimensions();
        Ok(Bitmap { width: w, height: h, data: img.into_raw() })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn rect(&self) -> IRect {
        IRect::new(0, 0, self.width as i32, self.height as i32)
    }

    #[inline]
    fn idx(&self, x: i32, y: i32) -> usize {
        (y as usize * self.width as usize + x as usize) * 4
    }

    #[inline]
    fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height
    }

    pub fn get_pixel(&self, x: i32, y: i32) -> Rgba {
        if !self.in_bounds(x, y) {
            return Rgba::default();
        }
        let i = self.idx(x, y);
        let d = &self.data[i..i + 4];
        Rgba::new(d[0], d[1], d[2], d[3])
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, c: Rgba) {
        if self.in_bounds(x, y) {
            let i = self.idx(x, y);
            self.data[i..i + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }

    pub fn clear(&mut self) {
        self.data.fill(0);
    }

    pub fn clear_rect(&mut self, r: IRect) {
        self.fill_rect(r, Rgba::default());
    }

    pub fn fill_rect(&mut self, r: IRect, c: Rgba) {
        let Some(r) = r.intersect(&self.rect()) else { return };
        let px = [c.r, c.g, c.b, c.a];
        for y in r.y..r.y + r.h {
            let i = self.idx(r.x, y);
            for p in self.data[i..i + r.w as usize * 4].chunks_exact_mut(4) {
                p.copy_from_slice(&px);
            }
        }
    }

    pub fn gradient_fill_rect(&mut self, r: IRect, c1: Rgba, c2: Rgba, vertical: bool) {
        let Some(clip) = r.intersect(&self.rect()) else { return };
        // Interpolation runs over the unclipped rect so clipping does not change colours.
        let n = if vertical { r.h } else { r.w } as i64 - 1;
        let lerp = |a: u8, b: u8, i: i64| -> u8 {
            if n <= 0 {
                return a;
            }
            ((a as i64 * (n - i) + b as i64 * i) * 2 + n).div_euclid(2 * n) as u8
        };
        let color_at = |i: i64| -> [u8; 4] {
            [lerp(c1.r, c2.r, i), lerp(c1.g, c2.g, i), lerp(c1.b, c2.b, i), lerp(c1.a, c2.a, i)]
        };
        for y in clip.y..clip.y + clip.h {
            let row_c = vertical.then(|| color_at((y - r.y) as i64));
            for x in clip.x..clip.x + clip.w {
                let c = row_c.unwrap_or_else(|| color_at((x - r.x) as i64));
                let i = self.idx(x, y);
                self.data[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    pub fn blt(&mut self, x: i32, y: i32, src: &Bitmap, src_rect: IRect, opacity: u8) {
        if opacity == 0 {
            return;
        }
        let Some(s) = src_rect.intersect(&src.rect()) else { return };
        let dst = IRect::new(x + (s.x - src_rect.x), y + (s.y - src_rect.y), s.w, s.h);
        let Some(d) = dst.intersect(&self.rect()) else { return };
        let sx = s.x + (d.x - dst.x);
        let sy = s.y + (d.y - dst.y);
        let op = opacity as u32;
        for row in 0..d.h {
            let si = src.idx(sx, sy + row);
            let di = self.idx(d.x, d.y + row);
            let n = d.w as usize * 4;
            let srow = &src.data[si..si + n];
            let drow = &mut self.data[di..di + n];
            for (sp, dp) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                blend_px(dp, sp[0], sp[1], sp[2], mul255(sp[3] as u32, op));
            }
        }
    }

    pub fn stretch_blt(&mut self, dst: IRect, src: &Bitmap, src_rect: IRect, opacity: u8) {
        if opacity == 0 || dst.w <= 0 || dst.h <= 0 || src_rect.w <= 0 || src_rect.h <= 0 {
            return;
        }
        if dst.w == src_rect.w && dst.h == src_rect.h {
            self.blt(dst.x, dst.y, src, src_rect, opacity);
            return;
        }
        let Some(cs) = src_rect.intersect(&src.rect()) else { return };
        let Some(d) = dst.intersect(&self.rect()) else { return };
        let sxs = src_rect.w as f32 / dst.w as f32;
        let sys = src_rect.h as f32 / dst.h as f32;
        let (cx0, cx1) = (cs.x as f32, (cs.x + cs.w) as f32);
        let (cy0, cy1) = (cs.y as f32, (cs.y + cs.h) as f32);
        let op = opacity as u32;
        for y in d.y..d.y + d.h {
            let fy = src_rect.y as f32 + (y - dst.y) as f32 * sys + 0.5 * sys;
            // Pixels mapping outside the clipped source are skipped, which shifts the
            // destination exactly as a clipped source rect would.
            if fy < cy0 || fy >= cy1 {
                continue;
            }
            let py = fy - 0.5;
            let y0f = py.floor();
            let ty = py - y0f;
            let y0 = (y0f as i32).clamp(cs.y, cs.y + cs.h - 1);
            let y1 = (y0f as i32 + 1).clamp(cs.y, cs.y + cs.h - 1);
            for x in d.x..d.x + d.w {
                let fx = src_rect.x as f32 + (x - dst.x) as f32 * sxs + 0.5 * sxs;
                if fx < cx0 || fx >= cx1 {
                    continue;
                }
                let px = fx - 0.5;
                let x0f = px.floor();
                let tx = px - x0f;
                let x0 = (x0f as i32).clamp(cs.x, cs.x + cs.w - 1);
                let x1 = (x0f as i32 + 1).clamp(cs.x, cs.x + cs.w - 1);
                let (r, g, b, a) = src.sample4(x0, x1, y0, y1, tx, ty);
                let di = self.idx(x, y);
                blend_px(&mut self.data[di..di + 4], r, g, b, mul255(a as u32, op));
            }
        }
    }

    /// Copies `src_rect` of `src` onto `dst` with nearest-neighbour sampling,
    /// so whole-number enlargements repeat each source pixel exactly. Sampling
    /// is done in integers to keep it exact for factors like 1/3. Clipping
    /// behaves as in [`Bitmap::stretch_blt`].
    pub fn stretch_blt_nearest(&mut self, dst: IRect, src: &Bitmap, src_rect: IRect, opacity: u8) {
        if opacity == 0 || dst.w <= 0 || dst.h <= 0 || src_rect.w <= 0 || src_rect.h <= 0 {
            return;
        }
        if dst.w == src_rect.w && dst.h == src_rect.h {
            self.blt(dst.x, dst.y, src, src_rect, opacity);
            return;
        }
        let Some(cs) = src_rect.intersect(&src.rect()) else { return };
        let Some(d) = dst.intersect(&self.rect()) else { return };
        // Source index of the pixel whose area contains the centre of destination pixel `i`.
        let map = |i: i32, d0: i32, dn: i32, s0: i32, sn: i32| -> i32 {
            let off = (2 * (i - d0) as i64 + 1) * sn as i64 / (2 * dn as i64);
            s0 + off as i32
        };
        let op = opacity as u32;
        for y in d.y..d.y + d.h {
            let sy = map(y, dst.y, dst.h, src_rect.y, src_rect.h);
            if sy < cs.y || sy >= cs.y + cs.h {
                continue;
            }
            for x in d.x..d.x + d.w {
                let sx = map(x, dst.x, dst.w, src_rect.x, src_rect.w);
                if sx < cs.x || sx >= cs.x + cs.w {
                    continue;
                }
                let si = src.idx(sx, sy);
                let (r, g, b, a) = (src.data[si], src.data[si + 1], src.data[si + 2], src.data[si + 3]);
                let di = self.idx(x, y);
                blend_px(&mut self.data[di..di + 4], r, g, b, mul255(a as u32, op));
            }
        }
    }

    /// Alpha-weighted bilinear sample so transparent texels do not bleed their colour.
    #[inline]
    fn sample4(&self, x0: i32, x1: i32, y0: i32, y1: i32, tx: f32, ty: f32) -> (u8, u8, u8, u8) {
        let taps = [
            (x0, y0, (1.0 - tx) * (1.0 - ty)),
            (x1, y0, tx * (1.0 - ty)),
            (x0, y1, (1.0 - tx) * ty),
            (x1, y1, tx * ty),
        ];
        let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (x, y, w) in taps {
            let i = self.idx(x, y);
            let p = &self.data[i..i + 4];
            let wa = w * p[3] as f32;
            r += p[0] as f32 * wa;
            g += p[1] as f32 * wa;
            b += p[2] as f32 * wa;
            a += wa;
        }
        if a <= 0.0 {
            return (0, 0, 0, 0);
        }
        (round_u8(r / a), round_u8(g / a), round_u8(b / a), round_u8(a))
    }

    pub fn hue_change(&mut self, hue: i32) {
        let hue = hue.rem_euclid(360);
        if hue == 0 {
            return;
        }
        let shift = hue as f32 / 60.0;
        for p in self.data.chunks_exact_mut(4) {
            let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let c = max - min;
            if c <= 0.0 {
                continue;
            }
            // HSV hue in sextants [0, 6).
            let h = if max == r {
                ((g - b) / c).rem_euclid(6.0)
            } else if max == g {
                (b - r) / c + 2.0
            } else {
                (r - g) / c + 4.0
            };
            let h = (h + shift).rem_euclid(6.0);
            let x = min + c * (1.0 - ((h % 2.0) - 1.0).abs());
            let (nr, ng, nb) = match h as u32 {
                0 => (max, x, min),
                1 => (x, max, min),
                2 => (min, max, x),
                3 => (min, x, max),
                4 => (x, min, max),
                _ => (max, min, x),
            };
            p[0] = round_u8(nr);
            p[1] = round_u8(ng);
            p[2] = round_u8(nb);
        }
    }

    pub fn blur(&mut self) {
        self.blur_radius(1);
    }

    /// Box blur over a (2r+1) x (2r+1) square, alpha-weighted, clamped at the
    /// edges. Radius 1 is RGSS's `blur`; larger radii give the same look on
    /// bitmaps stored at a higher detail scale.
    pub fn blur_radius(&mut self, radius: u32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let r = radius.max(1) as usize;
        if w == 0 || h == 0 {
            return;
        }
        let taps = 2 * r + 1;
        let n = (taps * taps) as u32;
        // Premultiplied separable box.
        let pre: Vec<[u32; 4]> = self
            .data
            .chunks_exact(4)
            .map(|p| {
                let a = p[3] as u32;
                [p[0] as u32 * a, p[1] as u32 * a, p[2] as u32 * a, a]
            })
            .collect();
        let mut tmp = vec![[0u32; 4]; w * h];
        for y in 0..h {
            let row = &pre[y * w..(y + 1) * w];
            for x in 0..w {
                let o = &mut tmp[y * w + x];
                for k in 0..taps {
                    let sx = (x + k).saturating_sub(r).min(w - 1);
                    for c in 0..4 {
                        o[c] += row[sx][c];
                    }
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                let mut s = [0u32; 4];
                for k in 0..taps {
                    let sy = (y + k).saturating_sub(r).min(h - 1);
                    for c in 0..4 {
                        s[c] += tmp[sy * w + x][c];
                    }
                }
                let i = (y * w + x) * 4;
                let out = &mut self.data[i..i + 4];
                if s[3] == 0 {
                    out.fill(0);
                    continue;
                }
                for c in 0..3 {
                    out[c] = ((s[c] + s[3] / 2) / s[3]).min(255) as u8;
                }
                out[3] = ((s[3] + n / 2) / n) as u8;
            }
        }
    }

    pub fn radial_blur(&mut self, angle: i32, division: i32) {
        let angle = angle.clamp(0, 360);
        let division = division.clamp(2, 100);
        let (w, h) = (self.width as i32, self.height as i32);
        if angle == 0 || w == 0 || h == 0 {
            return;
        }
        let src = self.clone();
        let rot: Vec<(f32, f32)> = (0..division)
            .map(|k| {
                let t = (k as f32 / (division - 1) as f32 - 0.5) * angle as f32;
                let r = t.to_radians();
                (r.cos(), r.sin())
            })
            .collect();
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let inv_n = 1.0 / division as f32;
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for &(c, s) in &rot {
                    let sx = (cx + dx * c - dy * s).floor() as i32;
                    let sy = (cy + dx * s + dy * c).floor() as i32;
                    if !src.in_bounds(sx, sy) {
                        continue;
                    }
                    let i = src.idx(sx, sy);
                    let p = &src.data[i..i + 4];
                    let pa = p[3] as f32;
                    r += p[0] as f32 * pa;
                    g += p[1] as f32 * pa;
                    b += p[2] as f32 * pa;
                    a += pa;
                }
                let i = self.idx(x, y);
                let out = &mut self.data[i..i + 4];
                if a <= 0.0 {
                    out.fill(0);
                    continue;
                }
                out[0] = round_u8(r / a);
                out[1] = round_u8(g / a);
                out[2] = round_u8(b / a);
                out[3] = round_u8(a * inv_n);
            }
        }
    }

    /// Blends `color` through an 8-bit coverage mask placed at (ox, oy), limited to `clip`.
    pub(crate) fn blend_mask(&mut self, ox: i32, oy: i32, mask: &[u8], mw: usize, mh: usize, color: Rgba, clip: IRect) {
        let area = IRect::new(ox, oy, mw as i32, mh as i32);
        let Some(c) = area.intersect(&clip).and_then(|c| c.intersect(&self.rect())) else { return };
        let ca = color.a as u32;
        for y in c.y..c.y + c.h {
            let mrow = &mask[(y - oy) as usize * mw..][..mw];
            for x in c.x..c.x + c.w {
                let cov = mrow[(x - ox) as usize] as u32;
                if cov == 0 {
                    continue;
                }
                let i = self.idx(x, y);
                blend_px(&mut self.data[i..i + 4], color.r, color.g, color.b, mul255(cov, ca));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = Rgba::new(255, 0, 0, 255);

    fn assert_send<T: Send>() {}

    #[test]
    fn types_are_send() {
        assert_send::<Bitmap>();
        assert_send::<Fonts>();
    }

    #[test]
    fn fill_clear_get_set() {
        let mut b = Bitmap::new(4, 3);
        assert_eq!(b.data().len(), 48);
        assert_eq!(b.get_pixel(1, 1), Rgba::default());
        b.set_pixel(1, 2, RED);
        assert_eq!(b.get_pixel(1, 2), RED);
        b.set_pixel(-1, 0, RED);
        b.set_pixel(4, 0, RED);
        assert_eq!(b.get_pixel(-1, 0), Rgba::default());
        assert_eq!(b.get_pixel(0, 3), Rgba::default());
        let c = Rgba::new(10, 20, 30, 40);
        b.fill_rect(IRect::new(-2, -2, 4, 4), c);
        assert_eq!(b.get_pixel(0, 0), c);
        assert_eq!(b.get_pixel(1, 1), c);
        assert_eq!(b.get_pixel(2, 0), Rgba::default());
        b.fill_rect(IRect::new(0, 0, 0, 5), RED);
        b.fill_rect(IRect::new(0, 0, -3, 5), RED);
        assert_eq!(b.get_pixel(0, 0), c);
        b.clear_rect(IRect::new(1, 1, 10, 10));
        assert_eq!(b.get_pixel(1, 1), Rgba::default());
        assert_eq!(b.get_pixel(1, 2), Rgba::default());
        assert_eq!(b.get_pixel(0, 1), c);
        b.clear();
        assert!(b.data().iter().all(|&v| v == 0));
        // Fill overwrites rather than blends.
        b.fill_rect(b.rect(), RED);
        b.fill_rect(b.rect(), Rgba::new(0, 0, 255, 10));
        assert_eq!(b.get_pixel(3, 2), Rgba::new(0, 0, 255, 10));
    }

    #[test]
    #[should_panic]
    fn from_rgba_len_mismatch() {
        Bitmap::from_rgba(2, 2, vec![0; 15]);
    }

    fn expected_over(s: Rgba, op: u8, d: Rgba) -> Rgba {
        let sa = (s.a as f64 * op as f64 / 255.0).round() / 255.0;
        let da = d.a as f64 / 255.0;
        let oa = sa + da * (1.0 - sa);
        if oa == 0.0 {
            return d;
        }
        let ch = |sc: u8, dc: u8| ((sc as f64 * sa + dc as f64 * da * (1.0 - sa)) / oa).round() as u8;
        Rgba::new(ch(s.r, d.r), ch(s.g, d.g), ch(s.b, d.b), (oa * 255.0).round() as u8)
    }

    #[test]
    fn blt_compositing() {
        let s = Rgba::new(200, 100, 50, 128);
        let src = Bitmap::from_rgba(1, 1, vec![s.r, s.g, s.b, s.a]);

        // Transparent destination: exact source colour, alpha scaled by opacity.
        let mut d = Bitmap::new(1, 1);
        d.blt(0, 0, &src, src.rect(), 255);
        assert_eq!(d.get_pixel(0, 0), s);
        let mut d = Bitmap::new(1, 1);
        d.blt(0, 0, &src, src.rect(), 128);
        assert_eq!(d.get_pixel(0, 0), Rgba::new(200, 100, 50, 64));

        // Opaque destination.
        let dc = Rgba::new(0, 0, 255, 255);
        let mut d = Bitmap::new(1, 1);
        d.set_pixel(0, 0, dc);
        d.blt(0, 0, &src, src.rect(), 255);
        assert_eq!(d.get_pixel(0, 0), Rgba::new(100, 50, 152, 255));
        assert_eq!(d.get_pixel(0, 0), expected_over(s, 255, dc));

        // Semi-transparent destination checked against the float formula.
        for &(dc, op) in &[(Rgba::new(10, 240, 30, 100), 255u8), (Rgba::new(90, 90, 90, 200), 77)] {
            let mut d = Bitmap::new(1, 1);
            d.set_pixel(0, 0, dc);
            d.blt(0, 0, &src, src.rect(), op);
            let got = d.get_pixel(0, 0);
            let exp = expected_over(s, op, dc);
            for (g, e) in [(got.r, exp.r), (got.g, exp.g), (got.b, exp.b), (got.a, exp.a)] {
                assert!((g as i32 - e as i32).abs() <= 1, "{got:?} vs {exp:?}");
            }
        }

        // Opaque source replaces; opacity 0 draws nothing.
        let mut d = Bitmap::new(1, 1);
        d.set_pixel(0, 0, dc);
        let solid = Bitmap::from_rgba(1, 1, vec![1, 2, 3, 255]);
        d.blt(0, 0, &solid, solid.rect(), 0);
        assert_eq!(d.get_pixel(0, 0), dc);
        d.blt(0, 0, &solid, solid.rect(), 255);
        assert_eq!(d.get_pixel(0, 0), Rgba::new(1, 2, 3, 255));
    }

    fn numbered(w: u32, h: u32) -> Bitmap {
        let mut b = Bitmap::new(w, h);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                b.set_pixel(x, y, Rgba::new(x as u8 * 10, y as u8 * 10, 7, 255));
            }
        }
        b
    }

    #[test]
    fn blt_clipping() {
        let src = numbered(4, 4);
        // Negative destination: top-left of source is cut off.
        let mut d = Bitmap::new(4, 4);
        d.blt(-1, -2, &src, src.rect(), 255);
        assert_eq!(d.get_pixel(0, 0), src.get_pixel(1, 2));
        assert_eq!(d.get_pixel(2, 1), src.get_pixel(3, 3));
        assert_eq!(d.get_pixel(3, 0), Rgba::default());
        assert_eq!(d.get_pixel(0, 2), Rgba::default());

        // Oversized/negative source rect: destination shifts by the clipped amount.
        let mut d = Bitmap::new(6, 6);
        d.blt(0, 0, &src, IRect::new(-1, -1, 100, 100), 255);
        assert_eq!(d.get_pixel(0, 0), Rgba::default());
        assert_eq!(d.get_pixel(1, 1), src.get_pixel(0, 0));
        assert_eq!(d.get_pixel(4, 4), src.get_pixel(3, 3));
        assert_eq!(d.get_pixel(5, 5), Rgba::default());

        // Entirely outside or empty: nothing happens, no panic.
        let mut d = Bitmap::new(2, 2);
        d.blt(10, 10, &src, src.rect(), 255);
        d.blt(-10, 0, &src, src.rect(), 255);
        d.blt(0, 0, &src, IRect::new(0, 0, 0, 4), 255);
        d.blt(0, 0, &src, IRect::new(5, 5, 2, 2), 255);
        assert!(d.data().iter().all(|&v| v == 0));
    }

    #[test]
    fn stretch_equal_size_matches_blt() {
        let mut src = numbered(5, 4);
        src.set_pixel(2, 2, Rgba::new(9, 9, 9, 100));
        let mut base = Bitmap::new(8, 8);
        base.fill_rect(IRect::new(0, 0, 8, 4), Rgba::new(50, 60, 70, 180));
        let sr = IRect::new(1, -1, 4, 4);
        let mut a = base.clone();
        let mut b = base.clone();
        a.blt(-1, 2, &src, sr, 200);
        b.stretch_blt(IRect::new(-1, 2, 4, 4), &src, sr, 200);
        assert_eq!(a.data(), b.data());
    }

    #[test]
    fn stretch_scaling() {
        // 2x upscale of a solid source fills the whole destination with the colour.
        let c = Rgba::new(30, 60, 90, 255);
        let mut src = Bitmap::new(2, 2);
        src.fill_rect(src.rect(), c);
        let mut d = Bitmap::new(4, 4);
        d.stretch_blt(d.rect(), &src, src.rect(), 255);
        assert!((0..4).all(|y| (0..4).all(|x| d.get_pixel(x, y) == c)));

        // Transparent neighbours must not darken edge colour.
        let mut src = Bitmap::new(2, 1);
        src.set_pixel(0, 0, Rgba::new(255, 255, 255, 255));
        let mut d = Bitmap::new(4, 1);
        d.stretch_blt(d.rect(), &src, src.rect(), 255);
        let p = d.get_pixel(1, 0);
        assert_eq!((p.r, p.g, p.b), (255, 255, 255));
        assert!(p.a > 0 && p.a < 255);

        // Downscale half.
        let src = numbered(4, 4);
        let mut d = Bitmap::new(2, 2);
        d.stretch_blt(d.rect(), &src, src.rect(), 255);
        assert_eq!(d.get_pixel(0, 0), Rgba::new(5, 5, 7, 255));
    }

    #[test]
    fn gradient_endpoints() {
        let c1 = Rgba::new(0, 100, 255, 255);
        let c2 = Rgba::new(255, 50, 0, 0);
        let mut b = Bitmap::new(10, 5);
        b.gradient_fill_rect(b.rect(), c1, c2, false);
        assert_eq!(b.get_pixel(0, 3), c1);
        assert_eq!(b.get_pixel(9, 3), c2);
        let mid = b.get_pixel(5, 0);
        assert!(mid.r > 100 && mid.r < 160);
        b.gradient_fill_rect(b.rect(), c1, c2, true);
        assert_eq!(b.get_pixel(7, 0), c1);
        assert_eq!(b.get_pixel(7, 4), c2);
        // Clipped gradient keeps the same colours as the unclipped one.
        let mut part = Bitmap::new(10, 1);
        part.gradient_fill_rect(IRect::new(-5, 0, 15, 1), c1, c2, false);
        assert_eq!(part.get_pixel(9, 0), c2);
        assert_ne!(part.get_pixel(0, 0), c1);
    }

    #[test]
    fn hue_change_behaviour() {
        let mut b = numbered(6, 6);
        b.set_pixel(0, 0, Rgba::new(12, 200, 99, 77));
        let orig = b.clone();
        b.hue_change(0);
        assert_eq!(b.data(), orig.data());
        b.hue_change(360);
        assert_eq!(b.data(), orig.data());
        b.hue_change(-720);
        assert_eq!(b.data(), orig.data());

        let mut r = Bitmap::new(1, 1);
        r.set_pixel(0, 0, Rgba::new(255, 0, 0, 128));
        r.hue_change(120);
        assert_eq!(r.get_pixel(0, 0), Rgba::new(0, 255, 0, 128));
        r.hue_change(120);
        assert_eq!(r.get_pixel(0, 0), Rgba::new(0, 0, 255, 128));

        // 180 + 180 returns to the start within rounding.
        let mut b = orig.clone();
        b.hue_change(180);
        b.hue_change(180);
        for (x, y) in b.data().iter().zip(orig.data()) {
            assert!((*x as i32 - *y as i32).abs() <= 1);
        }
    }

    #[test]
    fn blur_and_radial_blur() {
        let mut b = Bitmap::new(5, 5);
        b.set_pixel(2, 2, Rgba::new(255, 0, 0, 255));
        b.blur();
        let c = b.get_pixel(2, 2);
        let n = b.get_pixel(1, 1);
        assert!(c.a < 255 && c.a > 0);
        assert!(n.a > 0);
        // Alpha-aware: colour of spread pixels stays pure red, not darkened.
        assert_eq!((n.r, n.g, n.b), (255, 0, 0));
        assert_eq!(b.get_pixel(4, 4).a, 0);

        // Uniform image is unchanged by blur.
        let mut u = Bitmap::new(4, 4);
        u.fill_rect(u.rect(), Rgba::new(40, 80, 120, 200));
        let before = u.clone();
        u.blur();
        assert_eq!(u.data(), before.data());

        let mut r = Bitmap::new(21, 21);
        r.fill_rect(IRect::new(10, 0, 1, 10), Rgba::new(0, 0, 255, 255));
        r.radial_blur(90, 12);
        // Energy spreads sideways from the vertical line.
        assert!(r.get_pixel(13, 3).a > 0);
        assert!(r.get_pixel(10, 3).a < 255);
        let p = r.get_pixel(13, 3);
        assert_eq!((p.r, p.g, p.b), (0, 0, 255));
    }

    #[test]
    fn nearest_upscale_is_exact() {
        let src = numbered(5, 4);
        for k in [2, 3] {
            let mut d = Bitmap::new(5 * k, 4 * k);
            d.stretch_blt_nearest(d.rect(), &src, src.rect(), 255);
            for y in 0..(4 * k) as i32 {
                for x in 0..(5 * k) as i32 {
                    assert_eq!(d.get_pixel(x, y), src.get_pixel(x / k as i32, y / k as i32), "k={k} ({x},{y})");
                }
            }
        }
        // A sub-rectangle placed with an offset, partly off the destination.
        let mut d = Bitmap::new(6, 6);
        d.stretch_blt_nearest(IRect::new(-2, 2, 6, 6), &src, IRect::new(1, 1, 3, 3), 255);
        assert_eq!(d.get_pixel(0, 2), src.get_pixel(2, 1));
        assert_eq!(d.get_pixel(3, 5), src.get_pixel(3, 2));
        assert_eq!(d.get_pixel(0, 1), Rgba::default());
        // A source rect hanging off the source shifts the result like blt does.
        let mut d = Bitmap::new(8, 8);
        d.stretch_blt_nearest(IRect::new(0, 0, 8, 8), &src, IRect::new(-1, -1, 4, 4), 255);
        assert_eq!(d.get_pixel(1, 1), Rgba::default());
        assert_eq!(d.get_pixel(2, 2), src.get_pixel(0, 0));
        assert_eq!(d.get_pixel(7, 7), src.get_pixel(2, 2));
    }

    #[test]
    fn blur_radius_one_is_blur() {
        let mut a = numbered(7, 5);
        a.set_pixel(3, 2, Rgba::new(9, 200, 40, 30));
        let mut b = a.clone();
        a.blur();
        b.blur_radius(1);
        assert_eq!(a.data(), b.data());
        // A wider radius spreads a dot further.
        let mut c = Bitmap::new(9, 9);
        c.set_pixel(4, 4, Rgba::new(255, 0, 0, 255));
        c.blur_radius(2);
        assert!(c.get_pixel(2, 2).a > 0);
        assert_eq!(c.get_pixel(1, 1).a, 0);
    }

    #[test]
    fn decode_png() {
        let mut img = image::RgbaImage::new(3, 2);
        img.put_pixel(0, 0, image::Rgba([1, 2, 3, 4]));
        img.put_pixel(2, 1, image::Rgba([250, 128, 0, 255]));
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        let b = Bitmap::decode(&bytes).unwrap();
        assert_eq!((b.width(), b.height()), (3, 2));
        assert_eq!(b.get_pixel(0, 0), Rgba::new(1, 2, 3, 4));
        assert_eq!(b.get_pixel(2, 1), Rgba::new(250, 128, 0, 255));
        assert_eq!(b.get_pixel(1, 0), Rgba::default());
        assert!(Bitmap::decode(b"not an image").is_err());
    }
}
