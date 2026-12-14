#!/usr/bin/env python3
"""Draws the original title-screen art of the "Black Souls RE" rebrand mod.

Usage: python3 title_screen.py OUT_DIR      (normally mods/rebrand/Graphics/System)

Writes (prelude/title.rb puts them on screen):

  RGX_TitleLogo.png      the "BLACK SOULS RE" wordmark, drawn at twice the
                         logical size; the prelude shows it at zoom 0.5 so it
                         stays sharp when the engine renders at --scale 2
  RGX_TitleGlow.png      a soft halo behind the wordmark (same size), pulsed
                         by the prelude
  RGX_TitleFog.png       a seamless 256x256 wisp texture for a drifting Plane
  RGX_TitleVignette.png  640x480 darkening towards the corners
  RGX_TitleEmber.png     one 16x16 ember/ash mote

The wordmark needs a heavy display serif; the first one found from FONTS is
used (Noto Serif Display Black on most Linux systems, DejaVu Serif Bold as a
fallback). The font is only used here, to render the image; it is not shipped.
"""
import math
import os
import random
import sys

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

FONTS = [
    "/usr/share/fonts/noto/NotoSerifDisplay-Black.ttf",
    "/usr/share/fonts/truetype/noto/NotoSerifDisplay-Black.ttf",
    "/usr/share/fonts/noto/NotoSerif-Black.ttf",
    "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
]

K = 2                    # detail factor of the logo images
LOGO_W, LOGO_H = 600, 150  # logical size of the logo images


def font(size):
    for path in FONTS:
        if os.path.exists(path):
            return ImageFont.truetype(path, size)
    sys.exit("no serif font found; edit FONTS in title_screen.py")


def spaced(draw, xy, text, fnt, tracking, fill):
    """Draws `text` with extra space between letters; returns the end x."""
    x, y = xy
    for ch in text:
        draw.text((x, y), ch, font=fnt, fill=fill)
        x += draw.textlength(ch, font=fnt) + tracking
    return x - tracking


def spaced_width(draw, text, fnt, tracking):
    return sum(draw.textlength(c, font=fnt) for c in text) + tracking * (len(text) - 1)


def vgradient(w, h, top, bottom, mid=None):
    """A vertical gradient image; `mid` adds a bright band (a metal sheen)."""
    img = Image.new("RGB", (w, h))
    px = img.load()
    for y in range(h):
        t = y / max(1, h - 1)
        if mid is not None:
            # Sheen: bright at 35% of the height, falling off both ways.
            c = [a + (b - a) * t for a, b in zip(top, bottom)]
            s = max(0.0, 1.0 - abs(t - 0.38) / 0.22)
            c = [v + (m - v) * s * 0.7 for v, m in zip(c, mid)]
        else:
            c = [a + (b - a) * t for a, b in zip(top, bottom)]
        col = tuple(int(v) for v in c)
        for x in range(w):
            px[x, y] = col
    return img


def fill(img, mask, top, bottom, mid=None):
    """Paints `mask` with a vertical gradient spanning the mask's own height."""
    box = mask.getbbox()
    if not box:
        return
    l, t, r, b = box
    grad = vgradient(r - l, b - t, top, bottom, mid)
    img.paste(grad, (l, t), mask.crop(box))


def logo(out_dir):
    W, H = LOGO_W * K, LOGO_H * K
    main = font(58 * K)
    accent = font(30 * K)
    probe = ImageDraw.Draw(Image.new("L", (1, 1)))
    text, track = "BLACK SOULS", 5 * K
    tw = spaced_width(probe, text, main, track)
    x0 = (W - tw) / 2
    base = 76 * K  # baseline of the main line
    y_main = base - main.getmetrics()[0]

    m_main = Image.new("L", (W, H), 0)
    spaced(ImageDraw.Draw(m_main), (x0, y_main), text, main, track, 255)

    # "RE" centred under the name, between two rules that fade outwards,
    # each ending in a small diamond next to the letters.
    re_track = 10 * K
    rw = spaced_width(probe, "RE", accent, re_track)
    re_base = base + 44 * K
    m_acc = Image.new("L", (W, H), 0)
    spaced(ImageDraw.Draw(m_acc), ((W - rw) / 2, re_base - accent.getmetrics()[0]), "RE", accent, re_track, 255)

    m_rule = Image.new("L", (W, H), 0)
    rd = ImageDraw.Draw(m_rule)
    ry = re_base - 11 * K
    cx = W / 2
    inner = rw / 2 + 16 * K
    outer = tw / 2 - 6 * K
    for side in (-1, 1):
        for i in range(int(inner), int(outer)):
            t = (i - inner) / (outer - inner)
            a = int(255 * max(0.0, 1.0 - t) ** 1.4)
            x = cx + side * i
            rd.line([(x, ry), (x, ry + K - 1)], fill=a)
        dx = cx + side * (inner - 1 * K)
        s = 4 * K
        rd.polygon([(dx - s, ry + K / 2), (dx, ry - s), (dx + s, ry + K / 2), (dx, ry + s + K)], fill=255)

    letters = ImageChops.lighter(m_main, m_acc)
    shape = ImageChops.lighter(letters, m_rule)

    img = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    # Soft drop shadow, then a hard dark outline.
    shadow = shape.filter(ImageFilter.MaxFilter(5)).filter(ImageFilter.GaussianBlur(4 * K))
    shadow = shadow.point(lambda v: int(v * 0.9))
    img.paste((0, 0, 0, 255), (0, 3 * K), shadow)
    outline = shape.filter(ImageFilter.MaxFilter(2 * K + 3))
    img.paste((8, 4, 6, 255), (0, 0), outline)

    # Fills: cold bone-white metal for the name, blood red for RE and rules.
    fill(img, m_main, (242, 238, 230), (120, 114, 112), mid=(255, 253, 248))
    fill(img, m_acc, (240, 70, 56), (128, 12, 18), mid=(255, 140, 110))
    img.paste((176, 30, 32, 255), (0, 0), m_rule)

    # Engraved edge: a faint dark line just inside the top of each letter.
    inner_m = letters.filter(ImageFilter.MinFilter(3))
    edge = ImageChops.subtract(letters, inner_m).point(lambda v: v // 3)
    edge = ImageChops.multiply(ImageChops.offset(edge, 0, K), letters)
    img.paste((40, 30, 30, 255), (0, 0), edge)

    img.save(os.path.join(out_dir, "RGX_TitleLogo.png"))

    # Halo: a wide, dim red glow of the letter shapes; hotter around RE.
    g = m_main.filter(ImageFilter.MaxFilter(7)).filter(ImageFilter.GaussianBlur(12 * K))
    glow = Image.new("RGBA", (W, H), (150, 28, 30, 0))
    glow.putalpha(g.point(lambda v: min(255, int(v * 1.1))))
    a = ImageChops.lighter(m_acc, m_rule).filter(ImageFilter.MaxFilter(5)).filter(ImageFilter.GaussianBlur(8 * K))
    hot = Image.new("RGBA", (W, H), (255, 60, 36, 0))
    hot.putalpha(a.point(lambda v: min(255, int(v * 1.5))))
    glow = Image.alpha_composite(glow, hot)
    glow.save(os.path.join(out_dir, "RGX_TitleGlow.png"))


def fog(out_dir, n=256, seed=7):
    """Tileable value noise, a few octaves, shaped into wisps."""
    rnd = random.Random(seed)

    def octave(cells):
        grid = [[rnd.random() for _ in range(cells)] for _ in range(cells)]
        out = [[0.0] * n for _ in range(n)]
        for y in range(n):
            fy = y * cells / n
            y0 = int(fy)
            ty = fy - y0
            ty = ty * ty * (3 - 2 * ty)
            for x in range(n):
                fx = x * cells / n
                x0 = int(fx)
                tx = fx - x0
                tx = tx * tx * (3 - 2 * tx)
                a = grid[y0 % cells][x0 % cells]
                b = grid[y0 % cells][(x0 + 1) % cells]
                c = grid[(y0 + 1) % cells][x0 % cells]
                d = grid[(y0 + 1) % cells][(x0 + 1) % cells]
                out[y][x] = (a + (b - a) * tx) * (1 - ty) + (c + (d - c) * tx) * ty
        return out

    layers = [(4, 0.55), (8, 0.27), (16, 0.12), (32, 0.06)]
    acc = [[0.0] * n for _ in range(n)]
    for cells, w in layers:
        o = octave(cells)
        for y in range(n):
            row, src = acc[y], o[y]
            for x in range(n):
                row[x] += src[x] * w
    img = Image.new("RGBA", (n, n))
    px = img.load()
    for y in range(n):
        for x in range(n):
            v = max(0.0, min(1.0, (acc[y][x] - 0.42) / 0.4))
            v = v * v
            px[x, y] = (200, 205, 215, int(v * 150))
    img.save(os.path.join(out_dir, "RGX_TitleFog.png"))


def vignette(out_dir, w=640, h=480):
    img = Image.new("RGBA", (w, h))
    px = img.load()
    cx, cy = w / 2, h * 0.45
    for y in range(h):
        for x in range(w):
            dx, dy = (x - cx) / (w * 0.62), (y - cy) / (h * 0.66)
            d = math.sqrt(dx * dx + dy * dy)
            a = max(0.0, min(1.0, (d - 0.45) / 0.6))
            a = a * a * (3 - 2 * a)
            px[x, y] = (0, 0, 0, int(a * 225))
    img.save(os.path.join(out_dir, "RGX_TitleVignette.png"))


def ember(out_dir, s=16):
    """A hot core inside a wide orange halo (the prelude draws it additively)."""
    img = Image.new("RGBA", (s, s))
    px = img.load()
    c = (s - 1) / 2
    for y in range(s):
        for x in range(s):
            d = math.hypot(x - c, y - c) / (s / 2)
            core = max(0.0, 1.0 - d / 0.3)
            halo = max(0.0, 1.0 - d) ** 1.6
            g = int(120 + 120 * core)
            b = int(40 + 180 * core)
            a = int(255 * min(1.0, core + halo * 0.85))
            px[x, y] = (255, g, b, a)
    img.save(os.path.join(out_dir, "RGX_TitleEmber.png"))


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    out_dir = sys.argv[1]
    os.makedirs(out_dir, exist_ok=True)
    logo(out_dir)
    fog(out_dir)
    vignette(out_dir)
    ember(out_dir)


if __name__ == "__main__":
    main()
