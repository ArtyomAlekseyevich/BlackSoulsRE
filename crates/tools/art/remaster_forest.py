#!/usr/bin/env python3
"""Builds the tileset sheets of the remastered Holy Forest from the LPC
Revised terrain art (Eliza Wyatt and others, OGA-BY 3.0; see
mods/remaster/CREDITS.md).

Usage: python3 -I remaster_forest.py LPC_TERRAIN_DIR OUT_DIR [NOTES_DIR]

LPC_TERRAIN_DIR holds the files of https://github.com/ElizaWy/LPC/tree/main/Terrain
(trees_summer.png, terrain_summer.png, plants_summer.png, flowers.png,
mushrooms.png, "Rocks, Grasslands.png", Waterfall.png). Writes into OUT_DIR:

  RF_A1.png  A1 sheet: kind 4 = spring water (animated), kind 5 = waterfall
  RF_D.png   D sheet: trees, pines, their shadows, a seamless forest canopy,
             the waterfall's lip and splash
  RF_E.png   E sheet: bushes, ferns, tall grass, flowers, mushrooms, rocks
and into NOTES_DIR (default OUT_DIR):

  RF_layout.txt  where everything is, as tile ids, for the map builder
  RF_flags.txt   passage flags of the D and E sheets, `id flag` per line

The art is cut, repacked and recombined; pixels are not redrawn except
where noted (the canopy is composed from whole trees, the water's grass
shore is cut away so it sits on the map's own ground).
"""
import os
import sys

from PIL import Image

T = 32


def load(d, name):
    return Image.open(os.path.join(d, name)).convert("RGBA")


def tile(img, tx, ty, w=1, h=1):
    return img.crop((tx * T, ty * T, (tx + w) * T, (ty + h) * T))


def put(sheet, img, tx, ty):
    sheet.alpha_composite(img, (tx * T, ty * T))


def be_id(sheet_base, tx, ty):
    """Tile id of cell (tx, ty) on a B-E sheet whose first id is sheet_base."""
    return sheet_base + (ty * 8 + tx if tx < 8 else 128 + ty * 8 + tx - 8)


# ---- water -------------------------------------------------------------------

def is_shore_grass(p):
    r, g, b, a = p
    return a > 0 and g > b + 8 and g > r


def cut_grass(img):
    """The LPC water pieces with their grass shore made transparent, keeping
    water and the dark rim."""
    out = img.copy()
    px = out.load()
    for y in range(out.height):
        for x in range(out.width):
            if is_shore_grass(px[x, y]):
                px[x, y] = (0, 0, 0, 0)
    return out


def rim(img, width=3):
    """Darkens water near where the cut-away shore was, so the water has a
    bank line on every side, not only where LPC drew one."""
    out = img.copy()
    src = img.load()
    px = out.load()
    w, h = img.size
    for y in range(h):
        for x in range(w):
            if src[x, y][3] == 0:
                continue
            d = min((abs(dx) + abs(dy) for dx in range(-width, width + 1) for dy in range(-width, width + 1)
                     if 0 <= x + dx < w and 0 <= y + dy < h and src[x + dx, y + dy][3] == 0), default=99)
            if d <= width:
                k = 0.55 + 0.15 * (d - 1)
                r, g, b, a = px[x, y]
                px[x, y] = (int(r * k), int(g * k), int(b * k), a)
    return out


# The Holy Forest's own grass, darkest to lightest (colours measured from
# the game's grass tile, so LPC grass on the shore matches the ground).
GROUND_DARK = (66, 98, 14)
GROUND_LIGHT = (118, 156, 28)


def recolor_grass(img):
    """LPC grass in the map's own greens: each grass pixel keeps its
    brightness within LPC's grass range, mapped onto the ground's range."""
    out = img.copy()
    px = out.load()
    lum = lambda p: 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
    vals = [lum(px[x, y]) for y in range(out.height) for x in range(out.width) if is_shore_grass(px[x, y])]
    if not vals:
        return out
    lo, hi = min(vals), max(vals)
    for y in range(out.height):
        for x in range(out.width):
            p = px[x, y]
            if is_shore_grass(p):
                t = (lum(p) - lo) / max(hi - lo, 1)
                px[x, y] = tuple(int(a + (b - a) * t) for a, b in zip(GROUND_DARK, GROUND_LIGHT)) + (p[3],)
    return out


def floor_block(outer, inner, fill):
    """A VX Ace floor autotile block (64x96) from an LPC 3x3 outer ring
    (96x96), a 2x2 inner-corner island (64x64) and a full fill tile.

    LPC draws a border across the middle of its edge tiles; VX Ace expects
    it at the tile's edge. So VX's edge quarters come from the inner half
    of LPC's edge tiles (16..32 and 64..80), where the border runs."""
    q = 16
    blk = Image.new("RGBA", (64, 96))

    def quarter(src, sx, sy, dx, dy):
        blk.alpha_composite(src.crop((sx, sy, sx + q, sy + q)), (dx, dy))

    # Isolated tile: the inner quarters of the four outer corners.
    quarter(outer, 16, 16, 0, 0)
    quarter(outer, 64, 16, 16, 0)
    quarter(outer, 16, 64, 0, 16)
    quarter(outer, 64, 64, 16, 16)
    # Inner corners: water with a notch of shore in one corner, taken a
    # little away from the LPC island's middle, where only its edge is.
    quarter(inner, 40, 40, 32, 0)    # shore top-left
    quarter(inner, 8, 40, 48, 0)     # shore top-right
    quarter(inner, 40, 8, 32, 16)    # shore bottom-left
    quarter(inner, 8, 8, 48, 16)     # shore bottom-right
    # The big patch: border quarters along its sides, water in the middle.
    xs = [16, None, None, 64]
    for j in range(4):
        for i in range(4):
            if xs[i] is None or xs[j] is None:
                src, sx, sy = fill, (i % 2) * 16, (j % 2) * 16
                if xs[i] is not None:
                    src, sx, sy = outer, xs[i], 32 + (j % 2) * 16
                elif xs[j] is not None:
                    src, sx, sy = outer, 32 + (i % 2) * 16, xs[j]
            else:
                src, sx, sy = outer, xs[i], xs[j]
            quarter(src, sx, sy, i * 16, 32 + j * 16)
    return blk


def build_a1(d):
    terrain = load(d, "terrain_summer.png")
    fall = load(d, "Waterfall.png")
    a1 = Image.new("RGBA", (512, 384))
    # The grass shore is cut away so the water lies on the map's own
    # grass; a darker bank line keeps its edge readable.
    outer = rim(cut_grass(tile(terrain, 0, 10, 3, 3)))
    inner = rim(cut_grass(tile(terrain, 0, 13, 2, 2)))
    fill = tile(terrain, 1, 11)
    # Kind 4: x 8..13 tiles, three frames side by side. LPC water here is
    # one frame; the engine adds glints on water, so the frames repeat.
    blk = floor_block(outer, inner, fill)
    for f in range(3):
        a1.alpha_composite(blk, ((8 + 2 * f) * T, 0))
    # Kind 5: a waterfall strip (64x32 per frame) at x 14, frames stacked.
    # From the front-facing LPC waterfall (frames 3 tiles apart): the left
    # and right edges and the falling water in its middle.
    for f in range(3):
        src = tile(fall, 3 * f, 1, 3, 2)
        strip = Image.new("RGBA", (64, 32))
        strip.alpha_composite(src.crop((0, 16, 16, 48)), (0, 0))
        strip.alpha_composite(src.crop((32, 16, 64, 48)), (16, 0))
        strip.alpha_composite(src.crop((80, 16, 96, 48)), (48, 0))
        a1.alpha_composite(strip, (14 * T, f * T))
    return a1


# ---- trees ---------------------------------------------------------------------

# (column, row) of the top-left tile of 3x4 LPC trees: summer greens.
TREES = [(4, 0), (7, 0), (4, 4), (7, 4), (4, 8), (7, 8)]
PINES = [(4, 12), (7, 12)]
SHADOWS = [(0, 1), (0, 5)]


def canopy(trees_img, period=8, seed=7):
    """A seamless forest canopy, `period` x `period` tiles, composed of whole
    LPC crowns on a jittered, overlapping lattice drawn back to front over a
    shaded forest floor."""
    import random
    rnd = random.Random(seed)
    w = h = period * T
    out = Image.new("RGBA", (w, h), (30, 50, 28, 255))
    crowns = [tile(trees_img, x, y, 3, 3) for (x, y) in TREES]
    spots = []
    rows = 5
    for r in range(rows):
        cols = 4
        for c in range(cols):
            x = c * (w // cols) + (r % 2) * (w // cols // 2) + rnd.randint(-8, 8)
            y = r * (h // rows) + rnd.randint(-6, 6)
            spots.append((y, x, rnd.choice([0, 1, 2, 3, 4, 5, 4, 5])))
    # Every wrapped copy, drawn back to front by where it really is.
    copies = sorted((py + oy, px + ox, k) for (py, px, k) in spots for ox in (-w, 0, w) for oy in (-h, 0, h))
    for (py, px, k) in copies:
        crown = crowns[k]
        x, y = px - 48, py - 40
        sx0, sy0 = max(0, -x), max(0, -y)
        if sx0 >= crown.width or sy0 >= crown.height:
            continue
        dx, dy = max(0, x), max(0, y)
        if dx >= w or dy >= h:
            continue
        piece = crown.crop((sx0, sy0, crown.width, crown.height))
        piece = piece.crop((0, 0, min(piece.width, w - dx), min(piece.height, h - dy)))
        out.alpha_composite(piece, (dx, dy))
    return out


def build_d(d):
    trees = load(d, "trees_summer.png")
    fall = load(d, "Waterfall.png")
    sheet = Image.new("RGBA", (512, 512))
    layout = {}
    base = 512   # D sheet
    for i, (sx, sy) in enumerate(TREES):
        tx, ty = (i % 2) * 3, (i // 2) * 4
        put(sheet, tile(trees, sx, sy, 3, 4), tx, ty)
        layout[f"tree{i}"] = [[be_id(base, tx + c, ty + r) for c in range(3)] for r in range(4)]
    for i, (sx, sy) in enumerate(PINES):
        tx, ty = 8 + 3 * i, 0
        put(sheet, tile(trees, sx, sy, 3, 4), tx, ty)
        layout[f"pine{i}"] = [[be_id(base, tx + c, ty + r) for c in range(3)] for r in range(4)]
    for i, (sx, sy) in enumerate(SHADOWS):
        tx, ty = 3 * i, 12
        shade = tile(trees, sx, sy, 3, 1)
        # Half as dark: a shadow, not a hole in the ground.
        shade.putalpha(shade.split()[3].point(lambda a: a // 2))
        put(sheet, shade, tx, ty)
        layout[f"shadow{i}"] = [[be_id(base, tx + c, ty) for c in range(3)]]
    # Waterfall lip (top row of frame 0) and splash (bottom row).
    put(sheet, tile(fall, 0, 0, 3, 1), 8, 8)
    put(sheet, tile(fall, 0, 4, 3, 1), 8, 9)
    layout["fall_lip"] = [[be_id(base, 8 + c, 8) for c in range(3)]]
    layout["fall_splash"] = [[be_id(base, 8 + c, 9) for c in range(3)]]
    # A rock cliff for the waterfall to pour over: the grassy rim with its
    # rock lip, the top of the face, and the face (plain and with vines).
    cliff = load(d, "cliff_summer.png")
    for i, (sx, sy) in enumerate([(5, 7), (6, 7), (5, 8), (6, 8)]):
        put(sheet, tile(cliff, sx, sy), 8 + i, 10)
    for i, (sx, sy) in enumerate([(0, 10), (1, 10), (2, 10), (3, 10), (4, 10)]):
        put(sheet, tile(cliff, sx, sy), 8 + i, 11)
    layout["cliff_rim"] = [[be_id(base, 8, 10), be_id(base, 9, 10)]]
    layout["cliff_top"] = [[be_id(base, 10, 10), be_id(base, 11, 10)]]
    layout["cliff_face"] = [[be_id(base, 8 + i, 11) for i in range(5)]]
    # The leafless tree, for a touch of age.
    put(sheet, tile(trees, 0, 8, 3, 5), 13, 8)
    layout["deadtree"] = [[be_id(base, 13 + c, 8 + r) for c in range(3)] for r in range(5)]
    return sheet, layout


def build_e(d):
    plants = load(d, "plants_summer.png")
    flowers = load(d, "flowers.png")
    mush = load(d, "mushrooms.png")
    rocks = load(d, "Rocks, Grasslands.png")
    trees = load(d, "trees_summer.png")
    sheet = Image.new("RGBA", (512, 512))
    layout = {}
    base = 768   # E sheet
    # Left half: the forest floor (deep shade under the trees, LPC grass
    # darkened) and below it the plants' left half.
    terrain = load(d, "terrain_summer.png")
    import random
    rnd = random.Random(3)
    leafy = [tile(plants, x, y) for (x, y) in [(2, 0), (3, 0), (4, 0), (5, 0), (2, 1), (3, 1), (4, 1), (5, 1), (6, 0)]]
    for k, (sx, sy) in enumerate([(3, 2), (4, 2), (5, 2)]):
        # Undergrowth in deep shade: grass with leafy plants, all darkened.
        g = tile(terrain, sx, sy)
        for _ in range(2):
            p = rnd.choice(leafy)
            ox, oy = rnd.randint(-12, 12), rnd.randint(-12, 12)
            lay = Image.new("RGBA", (T, T))
            lay.alpha_composite(p.crop((max(0, -ox), max(0, -oy), T, T)), (max(0, ox), max(0, oy)))
            g.alpha_composite(lay)
        g = Image.eval(g.convert("RGB"), lambda v: int(v * 0.5)).convert("RGBA")
        put(sheet, g, k, 0)
    layout["floor"] = [[be_id(base, k, 0) for k in range(3)]]
    # (3, 0) stays empty: an invisible tile that blocks, under crowns.
    layout["blocker"] = [[be_id(base, 3, 0)]]
    put(sheet, plants.crop((0, 0, 8 * T, 5 * T)), 0, 8)
    layout["plants_a"] = [[be_id(base, c, 8 + r) for c in range(8)] for r in range(5)]
    # Right half: the plants' right half, flowers, mushrooms, rocks.
    put(sheet, plants.crop((8 * T, 0, 16 * T, 5 * T)), 8, 0)
    layout["plants_b"] = [[be_id(base, 8 + c, r) for c in range(8)] for r in range(5)]
    put(sheet, flowers.crop((0, 0, 8 * T, 5 * T)), 8, 5)
    layout["flowers"] = [[be_id(base, 8 + c, 5 + r) for c in range(8)] for r in range(5)]
    put(sheet, mush.crop((0, 0, 5 * T, 3 * T)), 8, 10)
    layout["mushrooms"] = [[be_id(base, 8 + c, 10 + r) for c in range(5)] for r in range(3)]
    put(sheet, rocks.crop((0, 0, 6 * T, 3 * T)), 8, 13)
    layout["rocks"] = [[be_id(base, 8 + c, 13 + r) for c in range(6)] for r in range(3)]
    return sheet, layout


def main():
    src, out = sys.argv[1], sys.argv[2]
    notes = sys.argv[3] if len(sys.argv) > 3 else out
    os.makedirs(out, exist_ok=True)
    os.makedirs(notes, exist_ok=True)
    build_a1(src).save(os.path.join(out, "RF_A1.png"))
    d_sheet, layout = build_d(src)
    d_sheet.save(os.path.join(out, "RF_D.png"))
    e_sheet, e_layout = build_e(src)
    layout.update(e_layout)
    e_sheet.save(os.path.join(out, "RF_E.png"))
    with open(os.path.join(notes, "RF_layout.txt"), "w") as f:
        for k, v in layout.items():
            f.write(f"{k} = {v}\n")
    flags(out, notes)



# ---- passage flags -------------------------------------------------------------

STAR, BLOCK, BUSHF = 0x10, 0x0F, 0x40


def flags(out_dir, notes_dir):
    """Passage flags for the D and E sheets, as `id flag` lines: crowns are
    drawn over characters, trunks block, the canopy and the waterfall
    block, tall grass is grass to wade through, and the rest blocks when
    it fills most of its tile."""
    ns = {}
    exec(open(os.path.join(notes_dir, "RF_layout.txt")).read(), {}, ns)
    out = {}
    for name in ("tree0", "tree1", "tree2", "tree3", "tree4", "tree5", "pine0", "pine1", "deadtree"):
        rows = ns[name]
        # The top of the crown is drawn over characters; the crown's base
        # blocks (it is what makes a forest of these trees solid) and is
        # drawn under them, so someone standing in front of a tree is in
        # front of it; of the trunk row only the trunk blocks.
        n = len(rows)
        for r, row in enumerate(rows):
            for c, i in enumerate(row):
                if r == n - 1:
                    out[i] = BLOCK if c == 1 else 0
                elif r == n - 2:
                    out[i] = BLOCK
                else:
                    out[i] = STAR
    for name in ("shadow0", "shadow1", "flowers", "mushrooms"):
        for row in ns[name]:
            for i in row:
                out[i] = 0
    for name in ("floor", "blocker", "fall_lip", "fall_splash", "cliff_rim", "cliff_top", "cliff_face"):
        for row in ns[name]:
            for i in row:
                out[i] = BLOCK
    e = Image.open(os.path.join(out_dir, "RF_E.png"))

    def cover(i):
        n = i - 768
        tx = (n // 128) * 8 + n % 8
        ty = (n % 128) // 8
        a = e.crop((tx * T, ty * T, (tx + 1) * T, (ty + 1) * T)).split()[3]
        return sum(a.histogram()[129:]) / (T * T)

    for name in ("plants_a", "rocks"):
        for row in ns[name]:
            for i in row:
                out[i] = BLOCK if cover(i) > 0.45 else 0
    # Rocks: all of a boulder blocks, not only its densest tiles; the two
    # pebbles at the end of the last row do not.
    for r, row in enumerate(ns["rocks"]):
        for c, i in enumerate(row):
            if cover(i) > 0.02:
                out[i] = 0 if (r == 2 and c >= 4) else BLOCK
    # The cypresses' tops block too: they stand in forest, which must stay solid.
    for i in ns["plants_a"][2][:3]:
        out[i] = BLOCK
    # Tall grass to wade through; lily pads, reeds and lotus sit on water,
    # so they must not make it walkable: drawn over, they let the water
    # below decide.
    for r, row in enumerate(ns["plants_b"]):
        for c, i in enumerate(row):
            grass = (r < 2 and c < 6) or (r >= 2 and c < 3)
            out[i] = (BUSHF if cover(i) > 0.05 else 0) if grass else STAR
    with open(os.path.join(notes_dir, "RF_flags.txt"), "w") as f:
        for i in sorted(out):
            f.write(f"{i} {out[i]}\n")




if __name__ == "__main__":
    main()
