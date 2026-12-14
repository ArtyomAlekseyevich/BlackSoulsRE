//! Font registry, glyph cache and single-line text rendering.

use crate::{Bitmap, IRect, Rgba};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub struct FontStyle {
    pub names: Vec<String>,
    pub size: u32,
    pub bold: bool,
    pub italic: bool,
    pub outline: bool,
    pub shadow: bool,
    pub color: Rgba,
    pub out_color: Rgba,
}

/// Horizontal shear for synthetic italics (about 11 degrees).
const ITALIC_SLANT: f32 = 0.2;
/// Narrowest horizontal squeeze applied to over-wide text.
const MIN_SQUEEZE: f32 = 0.6;
/// Cache entries kept before the cache is flushed; bounds memory for games that use many sizes.
const CACHE_LIMIT: usize = 8192;
/// Vertical padding of the text mask so glyphs exceeding ascent/descent and outlines survive.
const PAD_Y: i32 = 3;

struct Face {
    font: fontdue::Font,
    /// Lower-cased family names from the name table (all languages).
    families: Vec<String>,
    bold: bool,
    italic: bool,
    units_per_em: f32,
    /// hhea (or typo, when the font asks for it) ascender/descender in font units.
    ascent: f32,
    descent: f32,
}

impl Face {
    /// RGSS sizes are line heights, so rasterise at the em size where
    /// ascent - descent spans exactly `size` pixels. Fonts with broken
    /// vertical metrics fall back to em size == line height.
    fn px_for(&self, size: u32) -> f32 {
        let span = self.ascent - self.descent;
        if span > 0.0 {
            size as f32 * self.units_per_em / span
        } else {
            size as f32
        }
    }

    fn ascent_px(&self, size: u32) -> f32 {
        let span = self.ascent - self.descent;
        if span > 0.0 {
            size as f32 * self.ascent / span
        } else {
            size as f32 * 0.8
        }
    }
}

struct Glyph {
    xmin: i32,
    ymin: i32,
    w: usize,
    h: usize,
    advance: f32,
    coverage: Vec<u8>,
}

type GlyphKey = (u32, u16, u32);

#[derive(Default)]
struct GlyphCache {
    map: HashMap<GlyphKey, Glyph>,
}

impl GlyphCache {
    fn get(&mut self, faces: &[Face], key: GlyphKey) -> &Glyph {
        if !self.map.contains_key(&key) && self.map.len() >= CACHE_LIMIT {
            self.map.clear();
        }
        self.map.entry(key).or_insert_with(|| {
            let (m, coverage) = faces[key.0 as usize].font.rasterize_indexed(key.1, f32::from_bits(key.2));
            Glyph { xmin: m.xmin, ymin: m.ymin, w: m.width, h: m.height, advance: m.advance_width, coverage }
        })
    }
}

pub struct Fonts {
    faces: Vec<Face>,
    cache: Mutex<GlyphCache>,
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new()
    }
}

/// Resolved face plus which styles must be faked.
struct Pick {
    face: usize,
    fake_bold: bool,
    fake_italic: bool,
}

struct Placed {
    key: GlyphKey,
    pen: f32,
}

impl Fonts {
    pub fn new() -> Fonts {
        Fonts { faces: Vec::new(), cache: Mutex::new(GlyphCache::default()) }
    }

    /// Registers a TTF/OTF and returns its family name (from the font's name table).
    pub fn add_font(&mut self, bytes: Vec<u8>) -> Result<String, String> {
        let face = ttf_parser::Face::parse(&bytes, 0).map_err(|e| e.to_string())?;
        let mut families: Vec<String> = Vec::new();
        let mut primary: Option<(u8, String)> = None;
        for n in face.names() {
            let rank = match n.name_id {
                ttf_parser::name_id::FAMILY => 0,
                ttf_parser::name_id::TYPOGRAPHIC_FAMILY => 2,
                _ => continue,
            };
            let Some(s) = n.to_string() else { continue };
            if s.is_empty() {
                continue;
            }
            // Prefer the English legacy family name, as Windows/RGSS report it.
            let rank = if n.language_id == 0x0409 || n.platform_id == ttf_parser::PlatformId::Unicode {
                rank
            } else {
                rank + 1
            };
            if primary.as_ref().is_none_or(|(r, _)| rank < *r) {
                primary = Some((rank, s.clone()));
            }
            let lower = s.to_lowercase();
            if !families.contains(&lower) {
                families.push(lower);
            }
        }
        let (bold, italic) = (face.is_bold(), face.is_italic());
        let units_per_em = face.units_per_em() as f32;
        let (ascent, descent) = (face.ascender() as f32, face.descender() as f32);

        let font = fontdue::Font::from_bytes(bytes.as_slice(), fontdue::FontSettings::default())
            .map_err(|e| e.to_string())?;
        let name = match primary {
            Some((_, s)) => s,
            None => font.name().map(str::to_owned).ok_or("font has no readable family name")?,
        };
        if families.is_empty() {
            families.push(name.to_lowercase());
        }
        self.faces.push(Face { font, families, bold, italic, units_per_em, ascent, descent });
        Ok(name)
    }

    pub fn has(&self, family: &str) -> bool {
        let f = family.to_lowercase();
        self.faces.iter().any(|face| face.families.contains(&f))
    }

    fn best_in_family(&self, family: &str, bold: bool, italic: bool) -> Option<Pick> {
        let face = self
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.families.iter().any(|n| n == family))
            // Regular faces win ties so faking bold starts from a regular weight.
            .min_by_key(|(_, f)| ((f.bold != bold) as u8 * 2 + (f.italic != italic) as u8, f.bold as u8))?;
        let f = face.1;
        Some(Pick { face: face.0, fake_bold: bold && !f.bold, fake_italic: italic && !f.italic })
    }

    fn pick(&self, style: &FontStyle) -> Option<Pick> {
        for name in &style.names {
            if let Some(p) = self.best_in_family(&name.to_lowercase(), style.bold, style.italic) {
                return Some(p);
            }
        }
        let first = self.faces.first()?.families.first()?.clone();
        self.best_in_family(&first, style.bold, style.italic)
    }

    /// Lays out one line; returns placed glyphs and the advance width (excluding bold padding).
    fn layout(&self, cache: &mut GlyphCache, pick: &Pick, size: u32, text: &str, out: &mut Vec<Placed>) -> f32 {
        let mut pen = 0.0f32;
        let mut prev: Option<(usize, u16)> = None;
        for ch in text.chars() {
            if ch.is_control() {
                continue;
            }
            let primary = &self.faces[pick.face];
            let fi = if primary.font.has_glyph(ch) {
                pick.face
            } else {
                self.faces.iter().position(|f| f.font.has_glyph(ch)).unwrap_or(pick.face)
            };
            let face = &self.faces[fi];
            let gi = face.font.lookup_glyph_index(ch);
            let px = face.px_for(size);
            if let Some((pf, pg)) = prev {
                if pf == fi {
                    pen += face.font.horizontal_kern_indexed(pg, gi, px).unwrap_or(0.0);
                }
            }
            let key = (fi as u32, gi, px.to_bits());
            let adv = cache.get(&self.faces, key).advance;
            out.push(Placed { key, pen });
            pen += adv;
            prev = Some((fi, gi));
        }
        pen
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GlyphCache> {
        // A panic mid-insert leaves only a cache, which is always safe to reuse.
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// (width, height) of one line of text in pixels. Height is the style's size.
    pub fn text_size(&self, style: &FontStyle, text: &str) -> (u32, u32) {
        let Some(pick) = self.pick(style) else { return (0, style.size) };
        let mut placed = Vec::new();
        let w = self.layout(&mut self.lock(), &pick, style.size, text, &mut placed);
        if placed.is_empty() {
            return (0, style.size);
        }
        (w.ceil() as u32 + pick.fake_bold as u32, style.size)
    }

    /// align: 0 left, 1 centre, 2 right.
    pub fn draw_text(&self, bmp: &mut Bitmap, rect: IRect, text: &str, align: u8, style: &FontStyle) {
        self.draw_text_scaled(bmp, rect, text, align, style, 1);
    }

    /// Draws into a bitmap stored at `scale` pixels per logical pixel. `rect`
    /// and `style.size` are logical; glyphs are rasterised at `scale` times
    /// the size, and the outline, shadow offset and faked-bold smear grow by
    /// the same factor. The vertical placement and baseline are worked out in
    /// logical pixels first so text sits exactly where it would at scale 1.
    ///
    /// The drawn width at scale S is measured from the S-times-larger glyphs,
    /// so it can differ by a pixel or so from S times [`Fonts::text_size`]
    /// (which rounds up once at logical size). Text is kept inside its
    /// rectangle the same way as at scale 1: if it is wider than the
    /// rectangle it is squeezed to fit. A tiny tolerance stops float noise in
    /// the summed advances from triggering a squeeze for text that fits
    /// exactly at logical size.
    pub fn draw_text_scaled(&self, bmp: &mut Bitmap, rect: IRect, text: &str, align: u8, style: &FontStyle, scale: u32) {
        let s = scale.max(1) as i32;
        let rect = rect.scaled(s);
        let Some(clip) = rect.intersect(&bmp.rect()) else { return };
        let Some(pick) = self.pick(style) else { return };
        let logical = style.size;
        if logical == 0 {
            return;
        }
        let size = logical * s as u32;
        let mut cache = self.lock();
        let mut placed = Vec::new();
        let adv = self.layout(&mut cache, &pick, size, text, &mut placed);
        if placed.is_empty() {
            return;
        }
        let adv_up = if s > 1 { (adv - 1e-3 * s as f32).ceil() } else { adv.ceil() };
        let bold = if pick.fake_bold { s } else { 0 };
        let nat_w = adv_up as i32 + bold;
        let face = &self.faces[pick.face];
        let asc = face.ascent_px(size);
        let desc = size as f32 - asc;
        let (pad_l, pad_r) = if pick.fake_italic {
            ((desc * ITALIC_SLANT).ceil() as i32 + 2 * s, (asc * ITALIC_SLANT).ceil() as i32 + 2 * s)
        } else {
            (2 * s, 2 * s)
        };
        let pad_y = PAD_Y * s;
        let mw = (nat_w + pad_l + pad_r) as usize;
        let mh = (size as i32 + 2 * pad_y) as usize;
        let baseline = pad_y + face.ascent_px(logical).round() as i32 * s;

        let mut mask = vec![0u8; mw * mh];
        for p in &placed {
            let g = cache.get(&self.faces, p.key);
            let gx = pad_l + p.pen.round() as i32 + g.xmin;
            let gy = baseline - g.ymin - g.h as i32;
            stamp(&mut mask, mw, mh, g, gx, gy);
            for k in 1..=bold {
                stamp(&mut mask, mw, mh, g, gx + k, gy);
            }
        }
        drop(cache);

        if pick.fake_italic {
            mask = shear(&mask, mw, mh, baseline);
        }

        let mut squeeze_by = 1.0f32;
        let mut mw = mw;
        if nat_w > rect.w {
            squeeze_by = (rect.w as f32 / nat_w as f32).max(MIN_SQUEEZE);
            let (m, w) = squeeze(&mask, mw, mh, squeeze_by);
            mask = m;
            mw = w;
        }
        // A faked slant overhangs the advance width; count it so right-aligned text is not cut.
        let overhang = if pick.fake_italic { asc * ITALIC_SLANT } else { 0.0 };
        let tw = ((nat_w as f32 + overhang) * squeeze_by).ceil() as i32;
        let tx = rect.x
            + match align {
                1 => (rect.w - tw) / 2,
                2 => rect.w - tw,
                _ => 0,
            };
        let ox = tx - (pad_l as f32 * squeeze_by).round() as i32;
        let oy = rect.y + (rect.h / s - logical as i32) / 2 * s - pad_y;

        if style.outline {
            let mut dil = dilate(&mask, mw, mh);
            for _ in 1..s {
                dil = dilate(&dil, mw, mh);
            }
            bmp.blend_mask(ox, oy, &dil, mw, mh, style.out_color, clip);
        } else if style.shadow {
            let black = Rgba::new(0, 0, 0, style.color.a);
            bmp.blend_mask(ox + s, oy + s, &mask, mw, mh, black, clip);
        }
        bmp.blend_mask(ox, oy, &mask, mw, mh, style.color, clip);
    }
}

/// Max-combines a glyph's coverage into the mask so overlapping glyphs do not over-darken.
fn stamp(mask: &mut [u8], mw: usize, mh: usize, g: &Glyph, gx: i32, gy: i32) {
    for row in 0..g.h {
        let y = gy + row as i32;
        if y < 0 || y >= mh as i32 {
            continue;
        }
        let src = &g.coverage[row * g.w..(row + 1) * g.w];
        let dst = &mut mask[y as usize * mw..(y as usize + 1) * mw];
        for (col, &c) in src.iter().enumerate() {
            let x = gx + col as i32;
            if c != 0 && x >= 0 && (x as usize) < mw {
                let d = &mut dst[x as usize];
                *d = (*d).max(c);
            }
        }
    }
}

/// Shifts each row right in proportion to its height above the baseline.
fn shear(mask: &[u8], mw: usize, mh: usize, baseline: i32) -> Vec<u8> {
    let mut out = vec![0u8; mw * mh];
    for y in 0..mh {
        let s = (baseline as f32 - y as f32 - 0.5) * ITALIC_SLANT;
        let i = s.floor() as i32;
        let f = s - i as f32;
        let src = &mask[y * mw..(y + 1) * mw];
        let at = |x: i32| if x >= 0 && (x as usize) < mw { src[x as usize] as f32 } else { 0.0 };
        for x in 0..mw as i32 {
            let v = at(x - i) * (1.0 - f) + at(x - i - 1) * f;
            out[y * mw + x as usize] = (v + 0.5) as u8;
        }
    }
    out
}

/// Horizontal area-average resample by `scale` (< 1).
fn squeeze(mask: &[u8], mw: usize, mh: usize, scale: f32) -> (Vec<u8>, usize) {
    let nw = ((mw as f32 * scale).ceil() as usize).max(1);
    let inv = 1.0 / scale;
    let mut out = vec![0u8; nw * mh];
    for x in 0..nw {
        let a = x as f32 * inv;
        let b = ((x + 1) as f32 * inv).min(mw as f32);
        if b <= a {
            continue;
        }
        let (x0, x1) = (a.floor() as usize, (b.ceil() as usize).min(mw));
        for y in 0..mh {
            let row = &mask[y * mw..(y + 1) * mw];
            let mut sum = 0.0f32;
            for (sx, &v) in row.iter().enumerate().take(x1).skip(x0) {
                let lo = (sx as f32).max(a);
                let hi = ((sx + 1) as f32).min(b);
                sum += v as f32 * (hi - lo);
            }
            out[y * nw + x] = (sum / (b - a) + 0.5).min(255.0) as u8;
        }
    }
    (out, nw)
}

/// 3x3 max filter: a 1px outline footprint.
fn dilate(mask: &[u8], mw: usize, mh: usize) -> Vec<u8> {
    let mut horiz = vec![0u8; mw * mh];
    for y in 0..mh {
        let row = &mask[y * mw..(y + 1) * mw];
        for x in 0..mw {
            let l = row[x.saturating_sub(1)];
            let r = row[(x + 1).min(mw - 1)];
            horiz[y * mw + x] = row[x].max(l).max(r);
        }
    }
    let mut out = vec![0u8; mw * mh];
    for y in 0..mh {
        let (u, d) = (y.saturating_sub(1), (y + 1).min(mh - 1));
        for x in 0..mw {
            out[y * mw + x] = horiz[u * mw + x].max(horiz[y * mw + x]).max(horiz[d * mw + x]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finds a Latin-capable system font, or None to skip.
    fn system_font() -> Option<Vec<u8>> {
        let preferred = [
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/Library/Fonts/Arial.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ];
        for p in preferred {
            if let Ok(b) = std::fs::read(p) {
                return Some(b);
            }
        }
        let mut stack = vec![std::path::PathBuf::from("/usr/share/fonts")];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf")) {
                    if let Ok(b) = std::fs::read(&p) {
                        if fontdue::Font::from_bytes(b.as_slice(), Default::default())
                            .is_ok_and(|f| f.has_glyph('A') && f.has_glyph('z'))
                        {
                            return Some(b);
                        }
                    }
                }
            }
        }
        None
    }

    fn setup() -> Option<(Fonts, String)> {
        let bytes = system_font()?;
        let mut f = Fonts::new();
        let name = f.add_font(bytes).expect("system font parses");
        Some((f, name))
    }

    fn style(name: &str, size: u32) -> FontStyle {
        FontStyle {
            names: vec!["No Such Font".into(), name.into()],
            size,
            bold: false,
            italic: false,
            outline: false,
            shadow: false,
            color: Rgba::new(255, 255, 255, 255),
            out_color: Rgba::new(0, 0, 0, 128),
        }
    }

    fn changed_inside_only(before: &Bitmap, after: &Bitmap, r: IRect) -> usize {
        let mut changed = 0;
        for y in 0..after.height() as i32 {
            for x in 0..after.width() as i32 {
                if before.get_pixel(x, y) != after.get_pixel(x, y) {
                    let inside = x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
                    assert!(inside, "pixel ({x},{y}) changed outside {r:?}");
                    changed += 1;
                }
            }
        }
        changed
    }

    #[test]
    fn no_fonts() {
        let f = Fonts::new();
        let s = style("x", 24);
        assert_eq!(f.text_size(&s, "hello"), (0, 24));
        let mut b = Bitmap::new(10, 10);
        let full = b.rect();
        f.draw_text(&mut b, full, "hello", 0, &s);
        assert!(b.data().iter().all(|&v| v == 0));
        assert!(Fonts::new().add_font(vec![1, 2, 3]).is_err());
    }

    #[test]
    fn registry_and_text_size() {
        let Some((f, name)) = setup() else {
            eprintln!("no system font; skipping");
            return;
        };
        assert!(!name.is_empty());
        assert!(f.has(&name.to_uppercase()));
        assert!(!f.has("No Such Font"));
        let s = style(&name, 24);
        let (w1, h1) = f.text_size(&s, "A");
        let (w2, _) = f.text_size(&s, "AAAA");
        assert_eq!(h1, 24);
        assert!(w1 > 0 && w2 > w1 * 3, "{w1} {w2}");
        assert_eq!(f.text_size(&s, ""), (0, 24));
        let mut bold = s.clone();
        bold.bold = true;
        assert!(f.text_size(&bold, "AAAA").0 >= w2);
        // Unknown names fall back to the first registered font.
        assert_eq!(f.text_size(&style("nope", 24), "AAAA").0, w2);
    }

    #[test]
    fn draw_text_stays_in_rect() {
        let Some((f, name)) = setup() else {
            eprintln!("no system font; skipping");
            return;
        };
        for (outline, shadow, bold, italic) in
            [(false, false, false, false), (true, false, false, false), (false, true, true, true)]
        {
            for align in 0..3 {
                let mut s = style(&name, 20);
                s.outline = outline;
                s.shadow = shadow;
                s.bold = bold;
                s.italic = italic;
                let mut b = Bitmap::new(120, 60);
                b.fill_rect(b.rect(), Rgba::new(10, 20, 30, 255));
                let before = b.clone();
                let r = IRect::new(10, 15, 100, 30);
                f.draw_text(&mut b, r, "Hgjy Ag", align, &s);
                assert!(changed_inside_only(&before, &b, r) > 20);
            }
        }
        // Rect partly off-bitmap still works.
        let s = style(&name, 20);
        let mut b = Bitmap::new(40, 40);
        f.draw_text(&mut b, IRect::new(-20, -5, 60, 30), "Hello", 0, &s);
        assert!(b.data().chunks_exact(4).any(|p| p[3] > 0));
    }

    #[test]
    fn alignment_moves_text() {
        let Some((f, name)) = setup() else { return };
        let s = style(&name, 20);
        let leftmost = |align| {
            let mut b = Bitmap::new(200, 30);
            let full = b.rect();
            f.draw_text(&mut b, full, "Hi", align, &s);
            (0..200).find(|&x| (0..30).any(|y| b.get_pixel(x, y).a > 0)).unwrap()
        };
        let (l, c, r) = (leftmost(0), leftmost(1), leftmost(2));
        assert!(l < c && c < r, "{l} {c} {r}");
    }

    #[test]
    fn squeeze_keeps_within_rect() {
        let Some((f, name)) = setup() else {
            eprintln!("no system font; skipping");
            return;
        };
        let s = style(&name, 20);
        let text = "The quick brown fox jumps";
        let (nat, _) = f.text_size(&s, text);
        let rw = (nat as f32 * 0.8) as i32;
        let r = IRect::new(5, 5, rw, 24);
        let mut b = Bitmap::new(nat + 40, 40);
        let before = b.clone();
        f.draw_text(&mut b, r, text, 0, &s);
        assert!(changed_inside_only(&before, &b, r) > 50);
        // Glyphs reach close to the right edge: squeezed rather than clipped early.
        let rightmost = (0..b.width() as i32).rev().find(|&x| (0..40).any(|y| b.get_pixel(x, y).a > 0)).unwrap();
        assert!(rightmost >= r.x + rw - 4, "rightmost {rightmost}");

        // Beyond the 60% limit the overflow is clipped, still inside the rect.
        let r = IRect::new(5, 5, (nat as f32 * 0.3) as i32, 24);
        let mut b = Bitmap::new(nat + 40, 40);
        f.draw_text(&mut b, r, text, 1, &s);
        assert!(changed_inside_only(&before, &b, r) > 10);
    }

    /// Bounding box (x0, y0, x1, y1) of pixels with any alpha.
    fn ink(b: &Bitmap) -> Option<(i32, i32, i32, i32)> {
        let mut bb: Option<(i32, i32, i32, i32)> = None;
        for y in 0..b.height() as i32 {
            for x in 0..b.width() as i32 {
                if b.get_pixel(x, y).a > 0 {
                    bb = Some(match bb {
                        None => (x, y, x + 1, y + 1),
                        Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x + 1), e.max(y + 1)),
                    });
                }
            }
        }
        bb
    }

    #[test]
    fn scaled_text_covers_twice_the_extent() {
        let Some((f, name)) = setup() else { return };
        let s = style(&name, 20);
        let r = IRect::new(4, 3, 100, 24);
        let mut one = Bitmap::new(110, 30);
        f.draw_text(&mut one, r, "Hello Wg", 0, &s);
        let mut two = Bitmap::new(220, 60);
        f.draw_text_scaled(&mut two, r, "Hello Wg", 0, &s, 2);
        let (a0, b0, a1, b1) = ink(&one).unwrap();
        let (c0, d0, c1, d1) = ink(&two).unwrap();
        let (w1, h1, w2, h2) = (a1 - a0, b1 - b0, c1 - c0, d1 - d0);
        assert!((w2 - 2 * w1).abs() <= 3, "width {w1} vs {w2}");
        assert!((h2 - 2 * h1).abs() <= 3, "height {h1} vs {h2}");
        // Same place: the scaled ink starts within a pixel of twice the original.
        assert!((c0 - 2 * a0).abs() <= 2 && (d0 - 2 * b0).abs() <= 2, "{a0},{b0} vs {c0},{d0}");
        // Scale 1 through the scaled entry point is identical to draw_text.
        let mut same = Bitmap::new(110, 30);
        f.draw_text_scaled(&mut same, r, "Hello Wg", 0, &s, 1);
        assert_eq!(same.data(), one.data());
        // Text measured at logical size fits its rect at scale 3 without leaking out.
        for (outline, shadow) in [(true, false), (false, true)] {
            let mut st = style(&name, 20);
            st.outline = outline;
            st.shadow = shadow;
            let (w, _) = f.text_size(&st, "Measured fit");
            let r = IRect::new(2, 2, w as i32, 24);
            let mut b = Bitmap::new((w + 10) * 3, 90);
            let before = b.clone();
            f.draw_text_scaled(&mut b, r, "Measured fit", 2, &st, 3);
            let big = IRect::new(6, 6, w as i32 * 3, 72);
            assert!(changed_inside_only(&before, &b, big) > 50);
        }
    }

    #[test]
    fn text_color_and_coverage() {
        let Some((f, name)) = setup() else { return };
        let mut s = style(&name, 32);
        s.color = Rgba::new(255, 0, 0, 255);
        let mut b = Bitmap::new(60, 40);
        let full = b.rect();
        f.draw_text(&mut b, full, "I", 1, &s);
        // A stem of an "I" has fully covered pixels in exactly the text colour.
        assert!(b.data().chunks_exact(4).any(|p| p == [255, 0, 0, 255]));
        assert!(b.data().chunks_exact(4).all(|p| p[3] == 0 || (p[0] == 255 && p[1] == 0)));
    }
}
