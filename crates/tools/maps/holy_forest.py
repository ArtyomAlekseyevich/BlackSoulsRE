#!/usr/bin/env python3
"""Builds the remastered Holy Forest (map 010) as an editor script.

Usage:
  python3 holy_forest.py ORIGINAL_DUMP OUT_SCRIPT [--ascii]

ORIGINAL_DUMP is the original map's tiles, one row per line, each cell
"z0:z1:z2:z3:open"; it is only read to keep the ruined house exactly as
it was, since its door leads to map 014. Write it with the remaster mod
moved aside (so the game's own map loads):

  RGX_EVAL="300:\\$game_player.reserve_transfer(10, 15, 16, 2); 1;;340:m=\\$game_map; d=m.data;
    File.write('/abs/map10.txt', (0...m.height).map{|y| (0...m.width).map{|x|
    [d[x,y,0],d[x,y,1],d[x,y,2],d[x,y,3],[2,4,6,8].count{|r| m.passable?(x,y,r)}].join(':')
    }.join(' ')}.join(\\"\\n\\")); 1" target/debug/rgx-run game --frames 345 --autoplay 1-299

The script is run with

  rgx-editor game --map 10 --mod remaster --script "$(cat OUT_SCRIPT)" --shot x.png

and saves the map into mods/remaster/Data/Map010.rvdata2. Every event,
exit and arrival point stays where the game expects it; the generator
checks that they are on open ground and connected.

The map uses tileset 27 (crates/tools/maps/remaster/make_tileset.rb):
the game's own ground, walls, roofs and props (A2-A5, B, C) and new LPC
Revised art (A1 water and waterfall, D trees, E plants; see
mods/remaster/CREDITS.md). Run order: art/remaster_forest.py,
make_tileset.rb, this script, the editor.
"""
import math
import random
import sys
from collections import deque

W, H = 32, 35
rnd = random.Random(1010)

# ---- tile ids --------------------------------------------------------------------
GRASS = 1552          # A5 plain grass (game)
DIRT = 1554           # A5 pebbly dirt (game; soft edges from the engine's blend)
STONE = 1559          # A5 flagstones (game)
WATER_T = 2048 + 4 * 48   # A1 kind 4: LPC spring water, on the lower object layer
FALL_T = 2048 + 5 * 48    # A1 kind 5: LPC waterfall


def grid_of(text):
    """The id lists of RF_layout.txt."""
    ns = {}
    exec(text, {}, ns)
    return ns


LAYOUT = grid_of(open(__file__.rsplit("/", 1)[0] + "/remaster/RF_layout.txt").read())
TREES = [LAYOUT[f"tree{i}"] for i in range(6)]
PINES = [LAYOUT["pine0"], LAYOUT["pine1"]]
SHADOWS = [LAYOUT["shadow0"][0], LAYOUT["shadow1"][0]]
BLOCKER = LAYOUT["blocker"][0][0]  # invisible, blocks: keeps forest under crowns solid
LIP = LAYOUT["fall_lip"][0]
SPLASH = LAYOUT["fall_splash"][0]

# E sheet (LPC plants, flowers, mushrooms, rocks).
ROUND_BUSHES = [832, 833, 840, 841]
LEAFY = [834, 835, 836, 837, 842, 843, 844, 845, 838, 839, 846]
CYPRESS = [(848, 856), (849, 857), (850, 858)]
BIG_FERN = [[851, 852], [859, 860]]
GIANT_FERN = [[853, 854, 855], [861, 862, 863]]
FLOWERS = list(range(960, 976))
ROSES = list(range(952, 960))
MUSHROOMS = [976, 977, 978, 979, 980, 984, 985, 986, 987, 988, 992, 993, 994]
BIG_MUSHROOMS = [995, 996]
TUFTS = [896, 897, 898, 904, 905, 906]
TALL_GRASS = [(899, 907), (900, 908), (901, 909), (912, 920), (913, 921), (914, 922)]
LILIES = [916, 917, 924, 925, 932, 933, 902, 903, 910, 911]
REEDS = [918, 919, 926, 927, 934, 935]
PEBBLES = [1020, 1021]
BOULDERS = [[[1002, 1003], [1010, 1011]], [[1004, 1005], [1012, 1013]]]
BIG_ROCK = [[1000, 1001], [1008, 1009], [1016, 1017]]
FLAT_ROCK = [[1018, 1019]]
# Game props (B sheet).
STATUE = (224, 232)
PILLAR = (225, 233)
LOGS = (68, 69)

# ---- events and exits that must stay on open ground --------------------------
EVENTS = {
    (17, 16): "rabbit", (13, 11): "hero", (25, 12): "fairy", (10, 20): "campfire",
    (8, 27): "fairy", (21, 31): "glint", (21, 23): "glint", (11, 15): "glint",
    (4, 17): "glint", (26, 11): "glint", (8, 16): "fairy", (12, 25): "npc",
    (11, 25): "npc", (13, 25): "npc", (15, 19): "knight", (5, 20): "memory door",
    (26, 22): "elizabeth", (16, 15): "leaf", (24, 18): "dorothy", (7, 19): "vic",
    (20, 14): "jnu", (13, 10): "glint", (22, 8): "zukin", (21, 8): "polo",
    (6, 30): "event34", (5, 21): "glint",
}
EXITS = {(17, 0): "north", (31, 15): "east", (31, 16): "east", (31, 17): "east",
         (3, 34): "southwest", (19, 27): "house door"}
ARRIVALS = [(17, 1), (30, 16), (3, 33), (19, 27), (15, 16), (5, 19), (10, 19), (11, 20)]
# The pond's west edge holds two exits that stay water, as before.
KEEP_WATER = [(0, 9), (0, 10)]
HOUSE = (15, 23, 20, 30)   # x0, y0, x1, y1: the house itself, kept exactly


def in_house(x, y):
    x0, y0, x1, y1 = HOUSE
    return x0 <= x <= x1 and y0 <= y <= y1


def inside(c):
    return 0 <= c[0] < W and 0 <= c[1] < H


# ---- shapes -------------------------------------------------------------------
def ellipse(cx, cy, rx, ry, wobble=0.0, seed=0):
    r = random.Random(seed)
    phase = [r.random() * 6.28 for _ in range(3)]
    out = set()
    for y in range(H):
        for x in range(W):
            a = math.atan2(y - cy, x - cx)
            k = 1 + wobble * (0.5 * math.sin(3 * a + phase[0]) + 0.3 * math.sin(5 * a + phase[1]))
            if ((x - cx) / (rx * k)) ** 2 + ((y - cy) / (ry * k)) ** 2 <= 1:
                out.add((x, y))
    return out


def seg_dist(px, py, ax, ay, bx, by):
    dx, dy = bx - ax, by - ay
    t = 0 if dx == dy == 0 else max(0, min(1, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy))


def line(points, width):
    out = set()
    for y in range(H):
        for x in range(W):
            d = min(seg_dist(x, y, *points[i], *points[i + 1]) for i in range(len(points) - 1))
            if d <= width / 2:
                out.add((x, y))
    return out


def rect(x0, y0, x1, y1):
    return {(x, y) for x in range(x0, x1 + 1) for y in range(y0, y1 + 1)}


# ---- layout --------------------------------------------------------------------
OPEN = set()
OPEN |= line([(17, 0), (17, 3), (16, 6), (16, 9)], 3.4)             # north trail
OPEN |= ellipse(17, 14.5, 8.6, 6.4, 0.12, 1)                         # the glade
OPEN |= ellipse(23.5, 10, 4.2, 3.0, 0.15, 2)                         # picnic nook
OPEN |= line([(23, 16), (31, 16)], 3.6)                               # east trail
OPEN |= ellipse(25.5, 20.5, 4.0, 3.6, 0.15, 3)                       # east meadow
OPEN |= ellipse(7.5, 19, 5.4, 4.4, 0.12, 4)                          # west camp
OPEN |= ellipse(9, 27.5, 6.2, 4.6, 0.12, 5)                          # south meadow
OPEN |= line([(7, 30), (4, 32), (3, 34)], 3.0)                        # southwest trail
OPEN |= line([(12, 20), (10, 25)], 4.0)
OPEN |= line([(24, 22), (22, 28)], 3.0)
OPEN |= rect(13, 21, 23, 21)
OPEN |= rect(13, 22, 22, 31) - rect(*HOUSE)                         # around the house
WATER = ellipse(4.8, 10.8, 5.4, 3.0, 0.18, 6) | set(KEEP_WATER) | {(0, 11)}
WATER = {c for c in WATER if c[1] >= 8}
OPEN |= ellipse(5.5, 11, 7.0, 3.9, 0.1, 7)                           # the spring's banks
OPEN = {c for c in OPEN if inside(c)}
# A rounder spring: trim single-tile spikes, fill single-tile notches.
for _ in range(3):
    n4 = lambda c, S: sum((c[0] + dx, c[1] + dy) in S for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)))
    WATER = {c for c in WATER if n4(c, WATER) >= 2 or c in KEEP_WATER}
    WATER |= {(x, y) for y in range(8, H) for x in range(W) if (x, y) not in WATER and n4((x, y), WATER) >= 3}
# No waterfall or cliff (the user found them out of place).
CLIFF = set()
FALL = set()

PATHS = set()
PATHS |= line([(17, 0), (17, 3), (16, 6), (15.5, 9), (16, 12)], 1.7)
PATHS |= line([(19.5, 16), (31, 16)], 1.8)
PATHS |= line([(14, 17), (11, 19.5), (7, 21)], 1.6)
PATHS |= line([(16, 18.5), (12.5, 22), (10.5, 25.5), (7, 30), (4, 32), (3, 34)], 1.6)
PLAZA = ellipse(17, 15.8, 3.3, 2.7)

# Free-standing trees: (tree, top-left x, y); the trunk is at (x + 1, y + 3).
STANDING = [(4, 9, 6), (1, 24, 5), (3, 26, 12), (0, 1, 13), (5, 2, 22), (2, 22, 25),
            (1, 9, 30), (4, 27, 17), (3, 6, 23)]
STANDING_PINES = [(0, 12, 2), (1, 20, 2)]


def build(dump):
    grid = {(x, y): [GRASS, 0, 0] for y in range(H) for x in range(W)}
    notes = []
    forest = {(x, y) for y in range(H) for x in range(W)
              if (x, y) not in OPEN and (x, y) not in WATER and (x, y) not in FALL
              and (x, y) not in CLIFF and not in_house(x, y)}
    # Scraps of forest inside the clearings become thickets: a few bushes.
    scraps = set()
    seen = set()
    for c in sorted(forest):
        if c in seen:
            continue
        comp, todo = {c}, [c]
        seen.add(c)
        while todo:
            x, y = todo.pop()
            for d in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                n = (x + d[0], y + d[1])
                if n in forest and n not in seen:
                    seen.add(n)
                    comp.add(n)
                    todo.append(n)
        if len(comp) < 10 and not any(x in (0, W - 1) or y in (0, H - 1) for (x, y) in comp):
            scraps |= comp
    forest -= scraps

    for c in PATHS:
        grid[c][0] = DIRT
    for c in PLAZA:
        grid[c][0] = STONE
    for c in WATER:
        grid[c][1] = WATER_T
    for c in FALL:
        grid[c][1] = FALL_T

    taken = set(EVENTS) | set(EXITS) | set(ARRIVALS) | PATHS | PLAZA | WATER | FALL | CLIFF
    taken -= {(17, 14), (13, 15), (21, 15), (13, 18), (21, 18)}   # the shrine's stones
    upper = {}   # cells whose upper layer is spoken for
    lower = set(WATER) | set(FALL)   # cells whose lower object layer is spoken for

    def stamp(tiles, x0, y0, solid_rows, what):
        """Places a block of tiles on the upper layer; the rows in
        `solid_rows` (counted from the top) must not block anything."""
        cells = [(x0 + i, y0 + j) for j in range(len(tiles)) for i in range(len(tiles[0]))]
        for (cx, cy) in cells:
            if inside((cx, cy)) and ((cx, cy) in upper or in_house(cx, cy)):
                notes.append(f"{what} at {x0},{y0} overlaps")
                return False
        for j in solid_rows:
            for i in range(len(tiles[0])):
                c = (x0 + i, y0 + j)
                if c in taken or c in WATER:
                    notes.append(f"{what} at {x0},{y0} blocks {c}")
                    return False
        for j, row in enumerate(tiles):
            for i, t in enumerate(row):
                c = (x0 + i, y0 + j)
                if inside(c):
                    grid[c][2] = t
                    upper[c] = what
        for j in solid_rows:
            for i in range(len(tiles[0])):
                taken.add((x0 + i, y0 + j))
        return True


    # The plaza: a hooded saint and four standing stones.
    stamp([[STATUE[0]], [STATUE[1]]], 17, 13, [1], "statue")
    for (px, py) in [(13, 14), (21, 14), (13, 17), (21, 17)]:
        if (px, py + 1) not in taken:
            stamp([[PILLAR[0]], [PILLAR[1]]], px, py, [1], "pillar")

    # Free-standing trees, with their shadows on the ground.
    for (k, x0, y0) in STANDING:
        if stamp(TREES[k], x0, y0, [2, 3], f"tree{k}"):
            for i, t in enumerate(SHADOWS[k % 2]):
                c = (x0 + i, y0 + 3)
                if inside(c) and grid[c][1] == 0:
                    grid[c][1] = t
    for (k, x0, y0) in STANDING_PINES:
        stamp(PINES[k], x0, y0, [2, 3], f"pine{k}")

    # The forest itself: whole trees on a staggered lattice, rows two
    # tiles apart and trees three apart. A tree's top half is on the upper
    # layer and its bottom half (crown base and trunk) on the lower one, so
    # wherever two trees overlap the one in front draws over the one
    # behind, and the forest's edges are real crowns and trunks.
    keep_clear = set(EVENTS) | set(EXITS) | set(ARRIVALS)

    def plant(x0, y0):
        """A tree with its top-left at x0, y0, if it fits: its blocking
        lower half on forest, its crown top (walked under) anywhere but on
        events, exits and arrivals."""
        cells = [(x0 + i, y0 + j) for j in range(4) for i in range(3)]
        trunk = (x0 + 1, y0 + 3)
        base = [(x0 + i, y0 + 2) for i in range(3)] + [trunk]
        if trunk not in forest or any(inside(c) and c not in forest for c in base):
            return False
        if any(in_house(*c) or c in keep_clear for c in cells if inside(c)):
            return False
        top = [c for c in cells[:6] if inside(c)]
        bottom = [c for c in cells[6:] if inside(c)]
        if any(c in upper for c in top) or any(c in lower or c in WATER for c in bottom):
            return False
        tiles = PINES[rnd.randrange(2)] if rnd.random() < 0.15 else TREES[rnd.choice([0, 1, 2, 3, 4, 5, 4, 5])]
        for j, row in enumerate(tiles):
            for i, t in enumerate(row):
                c = (x0 + i, y0 + j)
                if not inside(c):
                    continue
                if j < 2:
                    grid[c][2] = t
                    upper[c] = "forest"
                else:
                    grid[c][1] = t
                    lower.add(c)
        taken.add(trunk)
        return True

    for k in range(-2, H // 2 + 3):
        y0 = 2 * k - 3
        shift = (2 * k) % 3   # each row two tiles over from the one behind: a brick pattern
        for x0 in range(shift - 3, W + 1, 3):
            plant(x0, y0)
    # Then a tree wherever one still fits, front to back.
    for (x, y) in sorted(forest, key=lambda c: (-c[1], c[0])):
        if (x, y) not in lower:
            for dx in (1, 0, 2):
                for dy in (3, 2):
                    if plant(x - dx, y - dy):
                        break
                else:
                    continue
                break

    # The forest stands on grass; the lower halves of its trees are what
    # block. Forest that no tree's lower half covers gets a round bush,
    # which blocks too.
    # Forest that no tree covers: where a crown hangs over it, it stays
    # solid (an invisible blocker); elsewhere it opens up as clearing,
    # with a plant here and there rather than a hedge of them.
    opened = set()
    for (x, y) in sorted(forest):
        c = (x, y)
        if c in lower:
            continue
        if c in upper:
            grid[c][1] = BLOCKER
            lower.add(c)
        else:
            opened.add(c)
    forest -= opened
    OPEN.update(opened)
    for c in sorted(opened):
        r = rnd.random()
        if r < 0.10:
            grid[c][2] = rnd.choice(ROUND_BUSHES)
            upper[c] = "bush"
            taken.add(c)
        elif r < 0.16 and (c[0], c[1] + 1) in opened and (c[0], c[1] + 1) not in upper:
            top, foot = rnd.choice(CYPRESS)
            grid[c][2] = top
            upper[c] = "cypress"
            below = (c[0], c[1] + 1)
            grid[below][1] = foot
            lower.add(below)
            taken |= {c, below}
        elif r < 0.30:
            grid[c][1] = rnd.choice(LEAFY + TUFTS)

    for c in sorted(scraps):
        if c not in upper and c not in lower and c not in taken:
            grid[c][2] = rnd.choice(ROUND_BUSHES + [LEAFY[0], LEAFY[4]])
            upper[c] = "thicket"
            taken.add(c)

    def free(c):
        return inside(c) and c in OPEN and c not in taken and not in_house(*c) \
            and grid[c][1] == 0 and c not in upper and c not in lower

    # Undergrowth along the forest's edge, flowers in the glade.
    for (x, y) in sorted(OPEN):
        c = (x, y)
        if not free(c):
            continue
        near = sum((x + dx, y + dy) in forest for dx in (-1, 0, 1) for dy in (-1, 0, 1))
        r = rnd.random()
        if near:
            if r < 0.22:
                grid[c][1] = rnd.choice(LEAFY)
            elif r < 0.32:
                grid[c][1] = rnd.choice(MUSHROOMS)
            elif r < 0.40:
                grid[c][2] = rnd.choice(ROUND_BUSHES)
                upper[c] = "bush"
                taken.add(c)
            elif r < 0.50:
                grid[c][1] = rnd.choice(TUFTS)
        elif r < 0.08:
            grid[c][1] = rnd.choice(FLOWERS)
        elif r < 0.12:
            grid[c][1] = rnd.choice(TUFTS)
    # Meadows of tall grass to wade through.
    for c in ellipse(8, 28.5, 3.0, 1.8, 0.4, 11) | ellipse(27, 21.5, 2.0, 1.5, 0.4, 12) \
            | ellipse(23, 12.5, 1.8, 1.1, 0.4, 13):
        if free(c) and (c[0], c[1] - 1) not in upper and rnd.random() < 0.8:
            top, foot = rnd.choice(TALL_GRASS)
            grid[c][1] = foot
            above = (c[0], c[1] - 1)
            if inside(above) and grid[above][2] == 0:
                grid[above][2] = top
                upper[above] = "grass"
    # Flower beds around the plaza and roses by the shrine.
    for c in ellipse(17, 15.8, 4.6, 3.8) - PLAZA:
        if free(c) and rnd.random() < 0.5:
            grid[c][1] = rnd.choice(FLOWERS + ROSES)
    # Reeds on the spring's banks, lilies on the water.
    for c in sorted(WATER):
        x, y = c
        if c in KEEP_WATER or c[1] <= 8:
            continue
        shore = any((x + dx, y + dy) not in WATER for dx in (-1, 0, 1) for dy in (-1, 0, 1))
        r = rnd.random()
        if shore and r < 0.35:
            grid[c][2] = rnd.choice(REEDS)
            upper[c] = "reed"
        elif not shore and r < 0.25:
            grid[c][2] = rnd.choice(LILIES)
            upper[c] = "lily"
    # A few big pieces: ferns, boulders, a fallen log, big mushrooms.
    for (tiles, x0, y0, what) in [(GIANT_FERN, 1, 18, "giant fern"), (BIG_FERN, 27, 9, "fern"),
                                  (BIG_FERN, 3, 27, "fern"), ([[LOGS[0], LOGS[1]]], 8, 22, "log")]:
        stamp(tiles, x0, y0, list(range(len(tiles))), what)

    # Rocks and boulders around the map, each kept only if everything that
    # must be reachable still is; a few stones lie about each one.
    def reachable(blocked):
        walk = {c for c in OPEN if c not in WATER and c not in blocked} | {c for c in grid if in_house(*c)}
        start = (17, 1)
        seen, todo = {start}, deque([start])
        while todo:
            x, y = todo.popleft()
            for d in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                n = (x + d[0], y + d[1])
                if n in walk and n not in seen:
                    seen.add(n)
                    todo.append(n)
        return all(c in seen or in_house(*c) for c in list(EVENTS) + list(EXITS) + ARRIVALS)

    blocked = {c for c in taken if c not in EVENTS and c not in EXITS and c not in ARRIVALS
               and c not in PATHS and c not in PLAZA and c not in WATER}
    spots = sorted(c for c in OPEN if free(c))
    rnd.shuffle(spots)
    placed = 0
    for (x0, y0) in spots:
        if placed >= 14:
            break
        kind = rnd.random()
        tiles = BIG_ROCK if kind < 0.2 else FLAT_ROCK if kind < 0.45 else rnd.choice(BOULDERS)
        cells = [(x0 + i, y0 + j) for j in range(len(tiles)) for i in range(len(tiles[0]))]
        if not all(free(c) and c not in upper for c in cells):
            continue
        # Not hard against a path, the plaza or another rock.
        around = {(cx + dx, cy + dy) for (cx, cy) in cells for dx in (-1, 0, 1) for dy in (-1, 0, 1)}
        if around & (PATHS | PLAZA | set(EVENTS) | set(ARRIVALS)) or any(upper.get(c) == "rock" for c in around):
            continue
        if not reachable(blocked | set(cells)):
            continue
        for j, row in enumerate(tiles):
            for i, t in enumerate(row):
                c = (x0 + i, y0 + j)
                grid[c][2] = t
                upper[c] = "rock"
        blocked |= set(cells)
        taken |= set(cells)
        placed += 1
        for c in sorted(around - set(cells)):
            if free(c) and rnd.random() < 0.3:
                grid[c][1] = rnd.choice(PEBBLES)
    notes.append(f"{placed} rocks")
    # Stones on the spring's banks.
    for (x, y) in sorted(OPEN):
        c = (x, y)
        if free(c) and any((x + dx, y + dy) in WATER for dx in (-1, 0, 1) for dy in (-1, 0, 1)) and rnd.random() < 0.18:
            grid[c][1] = rnd.choice(PEBBLES)
    for (x, y) in [(2, 16), (10, 29), (25, 23), (12, 13)]:
        if free((x, y)):
            grid[(x, y)][1] = rnd.choice(BIG_MUSHROOMS)
    for (x, y) in sorted(OPEN):
        if free((x, y)) and rnd.random() < 0.02:
            grid[(x, y)][1] = rnd.choice(PEBBLES)

    # The ruined house, exactly as it was.
    for y in range(H):
        for x in range(W):
            if in_house(x, y):
                grid[(x, y)] = list(dump[y][x][:3])
    return grid, forest, notes


def read_dump(path):
    rows = []
    for line_ in open(path):
        rows.append([tuple(int(v) for v in cell.split(":")) for cell in line_.split()])
    return rows


def check(grid, forest):
    """Every event, exit and arrival on open ground, all connected."""
    problems = []
    walk = {c for c in OPEN if c not in WATER} | {c for c in grid if in_house(*c)}
    for c, what in list(EVENTS.items()) + list(EXITS.items()):
        if c not in walk and not in_house(*c):
            problems.append(f"{what} at {c} is not on open ground")
    start = (17, 1)
    seen, todo = {start}, deque([start])
    while todo:
        x, y = todo.popleft()
        for d in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            n = (x + d[0], y + d[1])
            if n in walk and n not in seen:
                seen.add(n)
                todo.append(n)
    for c in list(EVENTS) + list(EXITS) + ARRIVALS:
        if c not in seen and not in_house(*c):
            problems.append(f"{c} ({EVENTS.get(c) or EXITS.get(c) or 'arrival'}) is cut off")
    return problems


def ascii_map(grid, forest):
    out = []
    for y in range(H):
        row = ""
        for x in range(W):
            c = (x, y)
            ch = "H" if in_house(x, y) else "~" if c in WATER else "|" if c in FALL else \
                "#" if c in forest else "@" if (c in EVENTS or c in EXITS) else \
                "o" if c in PLAZA else "=" if c in PATHS else "T" if grid[c][2] else "."
            row += ch
        out.append(f"{y:2d} {row}")
    return "\n".join(out)


def script(grid, dump):
    ops = ["tileset map", "layer 1", f"rect 0,0 {W - 1},{H - 1} {GRASS}"]
    for z in (2, 3):
        ops.append(f"layer {z}")
        for y in range(H):
            for x in range(W):
                if not in_house(x, y):
                    ops.append(f"erase {x},{y}")
    for z in (1, 2, 3):
        ops.append(f"layer {z}")
        for y in range(H):
            for x in range(W):
                t = grid[(x, y)][z - 1]
                if t and not (z == 1 and t == GRASS) and not in_house(x, y):
                    ops.append(f"paint {x},{y} {t}")
    # The house last, cell by cell, so nothing painted next to it reshapes it.
    for z in (1, 2, 3):
        ops.append(f"layer {z}")
        for y in range(H):
            for x in range(W):
                if in_house(x, y):
                    t = dump[y][x][z - 1]
                    ops.append(f"paint {x},{y} {t}" if t else f"erase {x},{y}")
    for y in range(H):
        for x in range(W):
            bits = dump[y][x][3] & 15
            if bits and not in_house(x, y):
                for q in range(4):
                    if bits & (1 << q):
                        ops.append(f"shadow {x},{y} {q} off")
    ops.append("save")
    return "; ".join(ops)


def main():
    dump = read_dump(sys.argv[1])
    grid, forest, notes = build(dump)
    for n in notes:
        print("note:", n, file=sys.stderr)
    problems = check(grid, forest)
    if "--ascii" in sys.argv:
        print(ascii_map(grid, forest))
    for p in problems:
        print("PROBLEM:", p, file=sys.stderr)
    open(sys.argv[2], "w").write(script(grid, dump))
    if problems:
        sys.exit(1)


if __name__ == "__main__":
    main()
