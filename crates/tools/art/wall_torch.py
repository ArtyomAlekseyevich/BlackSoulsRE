#!/usr/bin/env python3
"""Draws `!WallTorch.png`, an original character sheet of torches for the
lighting mod: light fixtures that are torches rather than lanterns.

Usage: python3 wall_torch.py OUT.png

Layout (a standard '!' sheet, 12x8 cells of 32x32; the engine draws a cell
with its bottom centre on the bottom centre of the light's tile):

  index 0  wall torch in an iron sconce
           direction 2: on a wall facing the viewer (a north wall)
           direction 4: on an east wall, bracket from the right
           direction 6: on a west wall, bracket from the left
           direction 8: the front sconce, unlit (burnt-out stub)
  index 1  standing torch on an iron pole
           direction 2: lit, 4/6/8: same (one look)

The three patterns of each row are flame frames. The flame's centre sits
about 7 px above the tile's centre, so lights using index 0 take
`offset = [0, -7]` (index 1: `offset = [0, -10]`).
"""
import math
import random
import sys

from PIL import Image

W, H = 32, 32

OUT = (28, 20, 16, 255)
IRON_D = (46, 44, 50, 255)
IRON = (78, 76, 84, 255)
IRON_L = (122, 120, 128, 255)
WOOD_D = (74, 44, 22, 255)
WOOD = (112, 70, 34, 255)
WOOD_L = (150, 100, 52, 255)
PITCH = (40, 28, 22, 255)
PITCH_L = (70, 48, 34, 255)
CHAR = (58, 50, 46, 255)
EMBER = (200, 70, 30, 255)

FLAME = [
    (176, 40, 12),   # outer rim
    (232, 100, 24),  # orange
    (252, 170, 48),  # yellow
    (255, 228, 140),  # hot
    (255, 250, 220),  # core
]


def put(im, x, y, c):
    if 0 <= x < im.width and 0 <= y < im.height:
        im.putpixel((x, y), c)


def blend(im, x, y, rgb, a):
    if not (0 <= x < im.width and 0 <= y < im.height) or a <= 0:
        return
    r, g, b, da = im.getpixel((x, y))
    sa = a / 255.0
    oa = sa + da / 255.0 * (1 - sa)
    if oa <= 0:
        return
    mix = lambda s, d: int((s * sa + d * (da / 255.0) * (1 - sa)) / oa)
    im.putpixel((x, y), (mix(rgb[0], r), mix(rgb[1], g), mix(rgb[2], b), int(oa * 255)))


def rect(im, x0, y0, x1, y1, c):
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            put(im, x, y, c)


def glow(im, cx, cy, radius, strength):
    """Soft warm halo, drawn first so everything else sits on it."""
    for y in range(int(cy - radius) - 1, int(cy + radius) + 2):
        for x in range(int(cx - radius) - 1, int(cx + radius) + 2):
            d = math.hypot(x + 0.5 - cx, y + 0.5 - cy) / radius
            if d < 1:
                blend(im, x, y, (255, 190, 90), int(strength * (1 - d) ** 2))


def flame(im, cx, base, frame, height=11, width=3.6):
    """A teardrop flame standing on (cx, base), swaying per frame."""
    rnd = random.Random(frame * 7 + 3)
    sway = [0.0, 0.9, -0.8][frame]
    tall = height + [0, 1, -1][frame]
    for y in range(base - tall, base + 1):
        t = (base - y) / tall          # 0 at the base, 1 at the tip
        half = width * (math.sin(min(1.0, (1 - t) * 1.25) * math.pi / 2) * (1 - t) ** 0.35)
        half *= 1.0 if t > 0.12 else 0.8 + t * 1.6
        off = sway * t * t * 2.2
        for x in range(int(cx - half - 2), int(cx + half + 3)):
            dx = (x + 0.5 - (cx + off)) / max(half, 0.6)
            if abs(dx) > 1:
                continue
            heat = (1 - abs(dx)) * (1 - t * 0.85)
            k = min(4, int(heat * 5.2))
            if t > 0.8:
                k = min(k, 2)
            put(im, x, y, FLAME[k] + (255,))
    # a lick of flame breaking off at the top, and a spark
    tip_y = base - tall - 2 - frame % 2
    put(im, int(cx + sway * 2.4), tip_y, FLAME[1] + (230,))
    sx = int(cx + rnd.choice([-3, -2, 2, 3]))
    sy = base - tall - 3 - rnd.randint(0, 3)
    put(im, sx, sy, FLAME[3] + (220,))


def handle(im, cx, top, bottom):
    """A wooden torch shaft, 3 px wide, with a pitch-soaked head."""
    for y in range(top, bottom + 1):
        put(im, cx - 2, y, OUT)
        put(im, cx - 1, y, WOOD_L)
        put(im, cx, y, WOOD)
        put(im, cx + 1, y, WOOD_D)
        put(im, cx + 2, y, OUT)
    # wrapped head
    for y in range(top - 3, top + 1):
        put(im, cx - 3, y, OUT)
        put(im, cx - 2, y, PITCH_L)
        put(im, cx - 1, y, PITCH_L if y % 2 else PITCH)
        put(im, cx, y, PITCH)
        put(im, cx + 1, y, PITCH if y % 2 else PITCH_L)
        put(im, cx + 2, y, PITCH)
        put(im, cx + 3, y, OUT)


def ring(im, cx, y):
    put(im, cx - 3, y, OUT)
    for x in range(cx - 2, cx + 3):
        put(im, x, y, IRON_L if x == cx - 2 else IRON)
    put(im, cx + 3, y, OUT)
    for x in range(cx - 3, cx + 4):
        put(im, x, y + 1, IRON_D if abs(x - cx) < 3 else OUT)


def plate(im, x0, y0, x1, y1):
    rect(im, x0, y0, x1, y1, OUT)
    rect(im, x0 + 1, y0 + 1, x1 - 1, y1 - 1, IRON)
    for x in range(x0 + 1, x1):
        put(im, x, y0 + 1, IRON_L)
    for x in range(x0 + 1, x1):
        put(im, x, y1 - 1, IRON_D)
    for (x, y) in ((x0 + 2, y0 + 2), (x1 - 2, y0 + 2), (x0 + 2, y1 - 2), (x1 - 2, y1 - 2)):
        put(im, x, y, IRON_L)


def wall_torch_front(im, ox, oy, frame, lit=True):
    cx = ox + 16
    if lit:
        glow(im, cx + 0.5, oy + 9, 12, 95)
    plate(im, cx - 4, oy + 20, cx + 4, oy + 30)       # wall plate
    handle(im, cx, oy + 15, oy + 26)
    ring(im, cx, oy + 18)
    if lit:
        flame(im, cx, oy + 13, frame, height=9)
    else:
        for x in range(cx - 2, cx + 3):
            put(im, x, oy + 11, CHAR)
        put(im, cx - 1, oy + 10, CHAR)
        put(im, cx, oy + 11, EMBER if frame == 1 else CHAR)
        if frame != 2:
            put(im, cx + 1, oy + 7 - frame, (150, 140, 130, 120))  # wisp of smoke


def wall_torch_side(im, ox, oy, frame, from_left):
    s = 1 if from_left else -1
    wall_x = ox + (3 if from_left else 28)
    cx = ox + 16 + s * -4      # torch leans out a little from its wall
    glow(im, cx + 0.5, oy + 9, 12, 95)
    # plate seen edge-on against the side wall
    rect(im, min(wall_x, wall_x + s * 2), oy + 19, max(wall_x, wall_x + s * 2), oy + 28, OUT)
    rect(im, min(wall_x, wall_x + s * 2), oy + 20, max(wall_x, wall_x + s * 2), oy + 27, IRON)
    # bracket arm from the wall to the ring
    x = wall_x + s * 2
    while x != cx:
        put(im, x, oy + 19, IRON)
        put(im, x, oy + 20, IRON_D)
        x += s
    handle(im, cx, oy + 15, oy + 26)
    ring(im, cx, oy + 18)
    flame(im, cx, oy + 13, frame, height=9)


def standing_torch(im, ox, oy, frame):
    cx = ox + 16
    glow(im, cx + 0.5, oy + 7, 12, 95)
    # tripod feet
    for i in range(4):
        put(im, cx - 2 - i, oy + 28 + i // 2, OUT)
        put(im, cx + 2 + i, oy + 28 + i // 2, OUT)
        put(im, cx - 1 - i, oy + 28 + i // 2, IRON)
        put(im, cx + 1 + i, oy + 28 + i // 2, IRON)
    # pole
    for y in range(oy + 14, oy + 30):
        put(im, cx - 1, y, OUT)
        put(im, cx, y, IRON_L if y % 5 else IRON)
        put(im, cx + 1, y, OUT)
    # basket
    for y in range(oy + 10, oy + 15):
        w = 3 + (14 - (y - oy)) // 2
        put(im, cx - w, y, OUT)
        put(im, cx + w, y, OUT)
        for x in range(cx - w + 1, cx + w):
            put(im, x, y, IRON_D if (x + y) % 2 else IRON)
    for x in range(cx - 4, cx + 5):
        put(im, x, oy + 9, PITCH_L)
    flame(im, cx, oy + 9, frame, height=7, width=4.2)


def main():
    out = sys.argv[1]
    sheet = Image.new("RGBA", (12 * W, 8 * H), (0, 0, 0, 0))

    def draw(index, direction, pattern, fn, *args, **kw):
        bx = (index % 4) * 3 + pattern
        by = (index // 4) * 4 + (direction - 2) // 2
        c = Image.new("RGBA", (W, H), (0, 0, 0, 0))   # clipped to its own cell
        fn(c, 0, 0, pattern, *args, **kw)
        sheet.paste(c, (bx * W, by * H))

    for p in range(3):
        draw(0, 2, p, wall_torch_front)
        draw(0, 4, p, wall_torch_side, from_left=False)
        draw(0, 6, p, wall_torch_side, from_left=True)
        draw(0, 8, p, wall_torch_front, lit=False)
        for d in (2, 4, 6, 8):
            draw(1, d, p, standing_torch)
    sheet.save(out)


if __name__ == "__main__":
    main()
