//! Pixel art for the windows the engine draws on walls (`[[window]]` in a
//! light file), generated so no image files are needed.
//!
//! Each window is a dark stone frame with a bevel (light top/left inner
//! edge, dark bottom/right), pale sky glass that is lighter at the top,
//! thin lead mullions and a stone sill along the bottom. Pixels are fully
//! opaque or fully transparent, from a small fixed palette.

use crate::lights::WindowStyle;

const OUTLINE: [u8; 3] = [0x14, 0x11, 0x10];
const FRAME: [u8; 3] = [0x4d, 0x43, 0x3c];
const BEVEL_LIGHT: [u8; 3] = [0x7d, 0x70, 0x64];
const BEVEL_DARK: [u8; 3] = [0x24, 0x1e, 0x1b];
const SILL_TOP: [u8; 3] = [0x7a, 0x6d, 0x61];
const SILL: [u8; 3] = [0x4c, 0x42, 0x3b];
const SILL_SHADOW: [u8; 3] = [0x1a, 0x16, 0x14];
const LEAD: [u8; 3] = [0x22, 0x1e, 0x1d];
/// Glass from the top of the window down.
const GLASS: [[u8; 3]; 4] = [[0xd8, 0xe6, 0xee], [0xbc, 0xd1, 0xe0], [0x9f, 0xb9, 0xcf], [0x86, 0xa2, 0xbc]];
const GLINT: [u8; 3] = [0xf2, 0xf7, 0xfa];

#[derive(Clone, Copy, PartialEq)]
enum Px {
    Clear,
    Frame,
    Glass,
}

/// Straight RGBA8 pixels, row-major, `w` x `h`, of a window in `style`
/// filling that size. Transparent outside the window's outline.
/// `WindowStyle::None` gives fully transparent pixels.
pub fn render(style: WindowStyle, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    if style == WindowStyle::None || w == 0 || h == 0 {
        return out;
    }
    let (wi, hi) = (w as i32, h as i32);
    let big = wi.min(hi) >= 48;
    // Frame thickness, sill height and how far the sill sticks out, in pixels.
    let t = if wi.min(hi) >= 24 { 3 } else { 2 };
    let sill_h = if hi >= 24 { 3 } else { 2 };
    let over = if wi >= 24 { 2 } else { 1 };
    let body = Body::new(style, wi, hi, sill_h, over);

    // The window's outline (frame + glass), then how deep each pixel lies
    // inside it: 1 on the outermost ring.
    let n = (wi * hi) as usize;
    let mut depth = vec![0i32; n];
    for y in 0..hi {
        for x in 0..wi {
            if body.inside(x, y) {
                depth[(y * wi + x) as usize] = i32::MAX;
            }
        }
    }
    let at = |d: &[i32], x: i32, y: i32| -> i32 {
        if x < 0 || y < 0 || x >= wi || y >= hi {
            0
        } else {
            d[(y * wi + x) as usize]
        }
    };
    for ring in 1..=t + 1 {
        let prev = depth.clone();
        for y in 0..hi {
            for x in 0..wi {
                let i = (y * wi + x) as usize;
                if prev[i] != i32::MAX {
                    continue;
                }
                let edge = (-1..=1).any(|dy| (-1..=1).any(|dx| at(&prev, x + dx, y + dy) == ring - 1));
                if edge {
                    depth[i] = ring;
                }
            }
        }
    }
    let kind = |x: i32, y: i32| -> Px {
        match at(&depth, x, y) {
            0 => Px::Clear,
            d if d <= t => Px::Frame,
            _ => Px::Glass,
        }
    };

    // Glass extent, for the gradient and the mullions.
    let (mut gx0, mut gy0, mut gx1, mut gy1) = (wi, hi, -1, -1);
    for y in 0..hi {
        for x in 0..wi {
            if kind(x, y) == Px::Glass {
                gx0 = gx0.min(x);
                gx1 = gx1.max(x);
                gy0 = gy0.min(y);
                gy1 = gy1.max(y);
            }
        }
    }
    let lead = body.mullions(style, gx0, gy0, gx1, gy1, big);

    let mut put = |x: i32, y: i32, c: [u8; 3]| {
        let i = ((y * wi + x) * 4) as usize;
        out[i..i + 3].copy_from_slice(&c);
        out[i + 3] = 255;
    };
    for y in 0..hi {
        for x in 0..wi {
            let d = at(&depth, x, y);
            match kind(x, y) {
                Px::Clear => {}
                Px::Frame => {
                    let c = if d == 1 {
                        OUTLINE
                    } else if d == t {
                        // The inner edge: lit where the glass is below or to
                        // the right of it (top and left sides).
                        let g = |dx, dy| kind(x + dx, y + dy) == Px::Glass;
                        if g(1, 0) || g(0, 1) {
                            if g(-1, 0) || g(0, -1) { BEVEL_DARK } else { BEVEL_LIGHT }
                        } else if g(-1, 0) || g(0, -1) {
                            BEVEL_DARK
                        } else if g(1, 1) {
                            BEVEL_LIGHT
                        } else {
                            BEVEL_DARK
                        }
                    } else {
                        FRAME
                    };
                    put(x, y, c);
                }
                Px::Glass => {
                    let c = if lead(x, y) {
                        LEAD
                    } else if style != WindowStyle::Round && glint(x, y, gx0, gy0, gx1, &lead) {
                        GLINT
                    } else {
                        glass(y, gy0, gy1, x)
                    };
                    put(x, y, c);
                }
            }
        }
    }

    // The sill: a ledge under the window, sticking out on each side; under
    // a round window, a short one centred below it.
    let (sx0, sx1) = if style == WindowStyle::Round {
        let d = body.x1 - body.x0 + 1;
        let sw = (d * 5 / 8).max(4);
        let sx0 = body.x0 + (d - sw) / 2;
        (sx0, sx0 + sw - 1)
    } else {
        (body.x0 - over, body.x1 + over)
    };
    // Right under the lowest drawn row (a circle's bottom may fall short of
    // its box).
    let top = (0..hi).rev().find(|&y| (0..wi).any(|x| depth[(y * wi + x) as usize] > 0)).unwrap_or(body.y1) + 1;
    for y in top..(top + sill_h).min(hi) {
        let row = y - top;
        for x in sx0.max(0)..=sx1.min(wi - 1) {
            let c = if row == 0 {
                if x == sx0 || x == sx1 { SILL } else { SILL_TOP }
            } else if row == sill_h - 1 || x == sx1 {
                SILL_SHADOW
            } else {
                SILL
            };
            put(x, y, c);
        }
    }
    out
}

/// Which pixels of `render(style, w, h)` are glass, as straight RGBA8:
/// opaque white on the glass, transparent on the frame, the lead, the sill
/// and outside the window. The light through a window makes these pixels
/// glow.
pub fn glow(style: WindowStyle, w: u32, h: u32) -> Vec<u8> {
    let mut out = render(style, w, h);
    for p in out.chunks_exact_mut(4) {
        let c = [p[0], p[1], p[2]];
        let glass = p[3] != 0 && (c == GLINT || GLASS.contains(&c));
        p.copy_from_slice(if glass { &[255; 4] } else { &[0; 4] });
    }
    out
}

/// Glass colour at row `y`: four bands from light (top) to darker, with a
/// checkered row where two bands meet.
fn glass(y: i32, gy0: i32, gy1: i32, x: i32) -> [u8; 3] {
    let span = (gy1 - gy0 + 1).max(1);
    let v = (y - gy0) * 8 / span; // 0..7
    let band = (v / 2) as usize;
    let edge_row = (y - gy0) * 8 % span < 8 && v % 2 == 0 && band > 0;
    if edge_row && (x + y) % 2 == 0 {
        GLASS[band - 1]
    } else {
        GLASS[band.min(3)]
    }
}

/// A short diagonal glare in the top-left of each pane.
fn glint(x: i32, y: i32, gx0: i32, gy0: i32, gx1: i32, lead: &impl Fn(i32, i32) -> bool) -> bool {
    // The pane's top-left: walk left and up to the nearest lead or edge.
    let mut px = x;
    while px > gx0 && !lead(px - 1, y) {
        px -= 1;
    }
    let mut py = y;
    while py > gy0 && !lead(x, py - 1) {
        py -= 1;
    }
    let mut qx = x;
    while qx < gx1 && !lead(qx + 1, y) {
        qx += 1;
    }
    let pane_w = qx - px + 1;
    if pane_w < 5 {
        return false;
    }
    let k = (x - px) + (y - py);
    let s = (pane_w / 3).max(2);
    let len = (pane_w / 3).max(2);
    (k == s || k == s + 2) && (x - px) < len + 1 && (y - py) <= s + 2
}

/// The window's outline within the image: everything above the sill.
struct Body {
    style: WindowStyle,
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    /// Where an arch or a slit's pointed top ends (first straight row).
    spring: i32,
}

impl Body {
    fn new(style: WindowStyle, w: i32, h: i32, sill_h: i32, over: i32) -> Body {
        let y1 = h - sill_h - 1;
        match style {
            WindowStyle::Slit => {
                // A narrow opening, even or odd like the image so it is centred.
                let mut sw = (w * 3 / 8).max(8).min(w - 2 * over);
                if (w - sw) % 2 != 0 {
                    sw += 1;
                }
                let x0 = (w - sw) / 2;
                Body { style, x0, x1: x0 + sw - 1, y0: 0, y1, spring: sw / 3 }
            }
            WindowStyle::Round => {
                let d = (w - 2).min(y1 + 1);
                let x0 = (w - d) / 2;
                let y0 = (y1 + 1 - d) / 2;
                Body { style, x0, x1: x0 + d - 1, y0, y1: y0 + d - 1, spring: 0 }
            }
            _ => {
                let (x0, x1) = (over, w - 1 - over);
                let half = (x1 - x0 + 1) / 2;
                let spring = if style == WindowStyle::Arched { half.min((y1 + 1) * 2 / 3) } else { 0 };
                Body { style, x0, x1, y0: 0, y1, spring }
            }
        }
    }

    fn inside(&self, x: i32, y: i32) -> bool {
        if x < self.x0 || x > self.x1 || y < self.y0 || y > self.y1 {
            return false;
        }
        // Pixel centres, relative to the middle of the body.
        let cx = (self.x0 + self.x1 + 1) as f32 / 2.0;
        let fx = x as f32 + 0.5 - cx;
        let fy = y as f32 + 0.5;
        let rx = (self.x1 - self.x0 + 1) as f32 / 2.0;
        match self.style {
            WindowStyle::Arched => {
                let ry = self.spring as f32;
                if fy >= ry || ry <= 0.0 {
                    return true;
                }
                let dy = (ry - fy) / ry;
                (fx / rx).powi(2) + dy * dy <= 1.0
            }
            WindowStyle::Slit => {
                // Chamfered top corners.
                let cut = self.spring as f32;
                fy + 0.5 >= cut - (rx - fx.abs() - 0.5)
            }
            WindowStyle::Round => {
                let cy = (self.y0 + self.y1 + 1) as f32 / 2.0;
                let r = rx;
                let dy = fy - cy;
                fx * fx + dy * dy <= r * r - r * 0.4
            }
            _ => true,
        }
    }

    /// Which glass pixels are lead (mullions, transoms, spokes).
    fn mullions(
        &self,
        style: WindowStyle,
        gx0: i32,
        gy0: i32,
        gx1: i32,
        gy1: i32,
        big: bool,
    ) -> impl Fn(i32, i32) -> bool {
        let gw = gx1 - gx0 + 1;
        let gh = gy1 - gy0 + 1;
        // Centred bars: two pixels wide when the glass is an even width so
        // both panes are the same size.
        let bar = |lo: i32, len: i32| -> (i32, i32) {
            let mid = lo + len / 2;
            if len % 2 == 0 { (mid - 1, mid) } else { (mid, mid) }
        };
        let none = (i32::MAX, i32::MIN);
        let (vx0, vx1) = match style {
            WindowStyle::Slit if gw >= 10 => bar(gx0, gw),
            WindowStyle::Slit => none,
            _ if gw >= 8 => bar(gx0, gw),
            _ => none,
        };
        let (hy0, hy1) = match style {
            WindowStyle::Arched if gh >= 8 => {
                // The transom at the arch's spring line.
                let y = self.spring.max(gy0 + 2).min(gy1 - 2);
                (y, y)
            }
            WindowStyle::Square | WindowStyle::Round if gh >= 8 => bar(gy0, gh),
            _ => none,
        };
        let round = style == WindowStyle::Round;
        let cx = (gx0 + gx1 + 1) as f32 / 2.0;
        let cy = (gy0 + gy1 + 1) as f32 / 2.0;
        // Small round windows get a plain cross; big ones a hub and spokes.
        let diagonals = round && big;
        let hub = (gw as f32 / 6.0).max(2.0);
        move |x: i32, y: i32| {
            if (vx0..=vx1).contains(&x) || (hy0..=hy1).contains(&y) {
                return true;
            }
            if round {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let r2 = dx * dx + dy * dy;
                // A small ring round the hub.
                if diagonals && (r2.sqrt() - hub).abs() < 0.5 {
                    return true;
                }
                if diagonals && (dx.abs() - dy.abs()).abs() < 0.75 && r2 > hub * hub {
                    return true;
                }
            }
            false
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    fn luma(p: [u8; 4]) -> u32 {
        p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32
    }

    const DRAWN: [WindowStyle; 4] = [WindowStyle::Arched, WindowStyle::Square, WindowStyle::Slit, WindowStyle::Round];

    #[test]
    fn buffers_are_sized_and_hard_edged() {
        for style in WindowStyle::ALL {
            for (w, h) in [(8, 8), (9, 13), (32, 32), (32, 64), (64, 64), (96, 40), (40, 96), (200, 8)] {
                let b = render(style, w, h);
                assert_eq!(b.len(), (w * h * 4) as usize);
                assert!(b.chunks(4).all(|p| p[3] == 0 || p[3] == 255), "{style:?} {w}x{h}");
                assert_eq!(b, render(style, w, h), "deterministic");
                if style != WindowStyle::None {
                    assert!(b.chunks(4).any(|p| p[3] == 255), "{style:?} {w}x{h} draws something");
                }
            }
        }
    }

    #[test]
    fn glow_covers_the_glass_and_nothing_else() {
        for style in [WindowStyle::Arched, WindowStyle::Square, WindowStyle::Slit, WindowStyle::Round] {
            let (w, h) = (32, 64);
            let art = render(style, w, h);
            let mask = glow(style, w, h);
            assert_eq!(mask.len(), art.len());
            let lit = mask.chunks_exact(4).filter(|p| p[3] == 255).count();
            assert!(lit > 100, "{style:?}: {lit} glass pixels");
            for (m, a) in mask.chunks_exact(4).zip(art.chunks_exact(4)) {
                assert!(m[3] == 0 || m[3] == 255);
                // Glass is pale; the frame and the lead are dark.
                let pale = a[3] == 255 && a[0] as u32 + a[1] as u32 + a[2] as u32 > 380;
                assert_eq!(m[3] == 255, pale, "{style:?}: {a:?}");
            }
        }
        // The corners outside an arch do not glow, nor does the sill.
        let mask = glow(WindowStyle::Arched, 32, 64);
        assert_eq!(px(&mask, 32, 3, 1)[3], 0);
        assert_eq!(px(&mask, 32, 16, 63)[3], 0);
        assert!(glow(WindowStyle::None, 8, 8).iter().all(|&b| b == 0));
    }

    #[test]
    fn none_is_empty() {
        assert!(render(WindowStyle::None, 32, 64).iter().all(|&b| b == 0));
    }

    #[test]
    fn outline_is_transparent_outside() {
        for (w, h) in [(32, 32), (32, 64), (64, 64)] {
            let b = render(WindowStyle::Arched, w, h);
            assert_eq!(px(&b, w, 0, 0)[3], 0);
            assert_eq!(px(&b, w, w - 1, 0)[3], 0);
            assert_eq!(px(&b, w, 3, 2)[3], 0, "inside the arch's corner");
            assert_eq!(px(&b, w, w / 2, 0)[3], 255, "the arch's crown");
            let r = render(WindowStyle::Round, w, h);
            assert_eq!(px(&r, w, 1, 1)[3], 0);
            assert_eq!(px(&r, w, w - 2, 1)[3], 0);
        }
    }

    #[test]
    fn glass_is_opaque_and_brighter_than_the_frame() {
        for style in DRAWN {
            for (w, h) in [(32u32, 32u32), (32, 64), (64, 64)] {
                let b = render(style, w, h);
                // A pane's middle, beside the central mullion.
                let gx = match style {
                    WindowStyle::Slit if w < 64 => w / 2,
                    WindowStyle::Slit => w / 2 - 4,
                    _ => w / 2 - w / 5,
                };
                let gy = h / 2 - h / 10;
                let g = px(&b, w, gx, gy);
                assert_eq!(g[3], 255, "{style:?} {w}x{h}");
                // The frame: first opaque pixel along that row from the left.
                let fx = (0..w).find(|&x| px(&b, w, x, gy)[3] == 255).unwrap();
                let f = px(&b, w, fx + 1, gy);
                assert!(luma(g) * 2 > luma(f) * 3, "{style:?} {w}x{h}: glass {g:?} frame {f:?}");
            }
        }
    }

    // PNG writing for looking at the art.
    fn crc32(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }

    fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        for row in rgba.chunks((w * 4) as usize) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        let mut z = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
        for (i, b) in blocks.iter().enumerate() {
            z.push((i + 1 == blocks.len()) as u8);
            z.extend_from_slice(&(b.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
            z.extend_from_slice(b);
        }
        let (mut a, mut s) = (1u32, 0u32);
        for &x in &raw {
            a = (a + x as u32) % 65521;
            s = (s + a) % 65521;
        }
        z.extend_from_slice(&((s << 16) | a).to_be_bytes());
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut c = kind.to_vec();
            c.extend_from_slice(data);
            out.extend_from_slice(&c);
            out.extend_from_slice(&crc32(&c).to_be_bytes());
        };
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(b"IHDR", &ihdr);
        chunk(b"IDAT", &z);
        chunk(b"IEND", &[]);
        out
    }

    /// Saves every style at the usual sizes, 8x, over brick, to the file
    /// named by `WINDOWART_PNG` (default: windows.png in the temp folder).
    #[test]
    #[ignore]
    fn contact_sheet() {
        let sizes = [(32u32, 32u32), (32, 64), (64, 64)];
        let cell = 72u32;
        let (sw, sh) = (cell * sizes.len() as u32, cell * DRAWN.len() as u32);
        let mut sheet = vec![0u8; (sw * sh * 4) as usize];
        for y in 0..sh {
            for x in 0..sw {
                // Grey bricks 16x8 with dark mortar, alternate rows offset.
                let off = if (y / 8) % 2 == 0 { 0 } else { 8 };
                let mortar = y % 8 == 7 || (x + off) % 16 == 15;
                let shade = ((x + off) / 16 * 7 + y / 8 * 13) % 3;
                let c = if mortar { 0x3a } else { 0x60 + shade as u8 * 6 };
                let i = ((y * sw + x) * 4) as usize;
                sheet[i..i + 4].copy_from_slice(&[c, c - 2, c - 4, 255]);
            }
        }
        for (row, &style) in DRAWN.iter().enumerate() {
            for (col, &(w, h)) in sizes.iter().enumerate() {
                let b = render(style, w, h);
                let (ox, oy) = (col as u32 * cell + 4, row as u32 * cell + 4);
                for y in 0..h {
                    for x in 0..w {
                        let p = px(&b, w, x, y);
                        if p[3] == 255 {
                            let i = (((oy + y) * sw + ox + x) * 4) as usize;
                            sheet[i..i + 4].copy_from_slice(&p);
                        }
                    }
                }
            }
        }
        let k = 8;
        let (bw, bh) = (sw * k, sh * k);
        let mut big = vec![0u8; (bw * bh * 4) as usize];
        for y in 0..bh {
            for x in 0..bw {
                let s = (((y / k) * sw + x / k) * 4) as usize;
                let d = ((y * bw + x) * 4) as usize;
                big[d..d + 4].copy_from_slice(&sheet[s..s + 4]);
            }
        }
        let path = std::env::var("WINDOWART_PNG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("windows.png"));
        std::fs::write(&path, png(bw, bh, &big)).unwrap();
    }
}
