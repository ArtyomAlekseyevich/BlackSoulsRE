//! VX Ace (RGSS3) tilemap geometry.
//!
//! Turns a VX Ace `map_data` table plus tileset `flags` into a list of textured quads
//! (source rectangle on one of the nine tileset sheets, destination rectangle on screen).
//! This crate is pure geometry: no GPU, no image decoding.
//!
//! # Tile id ranges
//!
//! | ids            | sheet            | layout                                         |
//! |----------------|------------------|------------------------------------------------|
//! | 0..1023        | B, C, D, E (5-8) | 256 per sheet, two 8x16-tile halves            |
//! | 1536..1663     | A5 (4)           | 8 tiles per row, 16 rows                       |
//! | 2048..2815     | A1 (0)           | 16 kinds x 48 shapes, animated water           |
//! | 2816..4351     | A2 (1)           | 32 kinds x 48 shapes, floor autotiles          |
//! | 4352..5887     | A3 (2)           | 32 kinds x 48 shapes (16 wall shapes used)     |
//! | 5888..8191     | A4 (3)           | 48 kinds x 48 shapes, floor / wall rows        |
//!
//! # Autotile block layouts (32 px tiles, 16 px quarters)
//!
//! Every autotile kind occupies a rectangular *block* on its sheet. A block's quarters are
//! addressed as `(qx, qy)` in 16 px units relative to the block's top-left corner.
//!
//! * **Floor block** (2x3 tiles = 64x96 px, 4x6 quarters): the top-left tile (quarters
//!   (0..1, 0..1)) is the isolated "icon" tile, the top-right tile (quarters (2..3, 0..1))
//!   holds the four inner corners, and the bottom 2x2 tiles (quarter rows 2..5) form a
//!   large patch: outer corners at (0,2) (3,2) (0,5) (3,5), edges along the sides and
//!   centre pieces at (1..2, 3..4). 48 shapes, see [`FLOOR`].
//! * **Wall block** (2x2 tiles = 64x64 px, 4x4 quarters): a 2x2 patch with corners,
//!   edges and centre. 16 shapes, bit 1 = left edge, 2 = top, 4 = right, 8 = bottom.
//!   See [`WALL`].
//! * **Waterfall block** (2x1 tiles = 64x32 px, 4x2 quarters): a 2-tile-wide strip,
//!   4 shapes (bit 1 = left edge, bit 2 = right edge). See [`WATERFALL`].
//!
//! # Sheet layouts (in 32 px tile units; `bx, by` = block origin)
//!
//! * **A1** (512x384 = 16x12 tiles), 16 kinds. Animated kinds hold their 3 frames side by
//!   side (frame `f` is at `bx + 2*f`); waterfalls hold their 3 frames stacked vertically
//!   (frame `f` at `by + f`).
//!   - kind 0 (sea):         bx = 0, by = 0, floor, animated horizontally
//!   - kind 1 (deep sea):    bx = 0, by = 3, floor, animated horizontally
//!   - kind 2 (decoration):  bx = 6, by = 0, floor, static
//!   - kind 3 (decoration):  bx = 6, by = 3, floor, static
//!   - kinds 4..15: with `tx = kind % 8`, `ty = kind / 8`:
//!     `bx = (tx / 4) * 8`, `by = ty * 6 + ((tx / 2) % 2) * 3`;
//!     even kinds are animated floor water at `bx + 2*f`;
//!     odd kinds are waterfalls at `bx + 6`, `by + f`, using the waterfall table.
//!     (So kind 4 = (8,0), 5 = (14,0), 6 = (8,3), 7 = (14,3), 8 = (0,6), 9 = (6,6),
//!     10 = (0,9), 11 = (6,9), 12 = (8,6), 13 = (14,6), 14 = (8,9), 15 = (14,9).)
//! * **A2** (512x384 = 16x12 tiles), 32 kinds, 8 per row: `bx = (k % 8) * 2`,
//!   `by = (k / 8) * 3`, floor table. Counter (0x80) kinds get the table-edge effect.
//! * **A3** (512x256 = 16x8 tiles), 32 kinds, 8 per row: `bx = (k % 8) * 2`,
//!   `by = (k / 8) * 2`, wall table.
//! * **A4** (512x480 = 16x15 tiles), 48 kinds in 6 rows of 8. Even rows `r` are roof/top
//!   kinds (floor table, 3 tiles tall), odd rows are wall kinds (wall table, 2 tiles tall):
//!   `bx = (k % 8) * 2`, `by = [0, 3, 5, 8, 10, 13][k / 8]`.
//! * **A5** (256x512): `sx = (n % 8) * 32`, `sy = (n / 8) * 32` with `n = id - 1536`.
//! * **B..E** (512x512): `n = id % 256`; `sx = ((n / 128) * 8 + n % 8) * 32`,
//!   `sy = ((n % 128) / 8) * 32`.

pub const TILE: i32 = 32;

/// Sheet index used for solid black, half-transparent shadow quads.
pub const SHADOW: u8 = 255;

/// Borrowed view of the map table. `data.len() == xsize * ysize * zsize`, zsize is 4.
pub struct MapData<'a> {
    pub xsize: usize,
    pub ysize: usize,
    pub zsize: usize,
    pub data: &'a [i16],
}

impl MapData<'_> {
    fn get(&self, x: usize, y: usize, z: usize) -> i16 {
        if z >= self.zsize {
            return 0;
        }
        self.data
            .get(x + self.xsize * (y + self.ysize * z))
            .copied()
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileQuad {
    /// Index 0..8 into the tileset bitmaps, or `SHADOW` for a solid shadow quad.
    pub sheet: u8,
    /// Source x, y, w, h in texels of that sheet (ignored for shadows).
    pub src: [f32; 4],
    /// Destination x, y, w, h in pixels, in SCREEN space: already offset by -ox/-oy.
    pub dst: [f32; 4],
}

#[derive(Default, Debug)]
pub struct Layers {
    /// Drawn below characters, in draw order (layer 0, layer 1, shadows, then non-star upper tiles).
    pub ground: Vec<TileQuad>,
    /// Drawn above characters: tiles whose flag has 0x10.
    pub above: Vec<TileQuad>,
    /// What each quad of `ground` is, for effects; same length as `ground`.
    pub ground_fx: Vec<TileFx>,
    /// What each quad of `above` is; same length as `above`.
    pub above_fx: Vec<TileFx>,
}

/// What a tile quad is, beyond its picture: lets the renderer add life to
/// it (swaying plants, glinting water, soft borders between floors).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TileFx {
    pub kind: FxKind,
    /// The tile id it was drawn from.
    pub id: i32,
    /// Map cell (wrapped into the map).
    pub cell: [u32; 2],
    /// Map pixel of the cell's top-left corner, not wrapped, so it runs on
    /// smoothly across a looping map's seam within one view.
    pub world: [f32; 2],
    /// Where the quad sits inside its cell, in pixels.
    pub local: [f32; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FxKind {
    #[default]
    None,
    /// A B-E tile on layer 1 or 2: a plant if its picture is leafy.
    Object,
    /// An A1 tile: water (or lava).
    Water,
    /// The floor material of a neighbouring cell spilling over the shared
    /// edge or corner into this one: (dx, dy) is where the neighbour is,
    /// each -1, 0 or 1. The two materials of an edge share one ragged
    /// border, pushed into one cell or the other by noise; `true` when
    /// this cell's material is the lower of the pair (it takes the
    /// neighbour where the noise is positive, the other cell where it is
    /// negative).
    Blend(i8, i8, bool),
}

/// Options for [`build_with`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildOptions {
    /// Add the ground blend: where two A2 floor kinds meet on layer 0, each
    /// cell also gets the plain middle of its neighbour's kind, as quads of
    /// kind [`FxKind::Blend`] drawn right after layer 0 (the renderer masks
    /// them to a ragged strip along the shared edge).
    pub blend_ground: bool,
}

const FLAG_STAR: i16 = 0x10;
const FLAG_COUNTER: i16 = 0x80;

const SHEET_A1: u8 = 0;
const SHEET_A2: u8 = 1;
const SHEET_A3: u8 = 2;
const SHEET_A4: u8 = 3;
const SHEET_A5: u8 = 4;
const SHEET_B: u8 = 5;

const ID_A5: i32 = 1536;
const ID_A1: i32 = 2048;
const ID_A2: i32 = 2816;
const ID_A3: i32 = 4352;
const ID_A4: i32 = 5888;
const ID_MAX: i32 = 8192;

const Q: f32 = 16.0;

/// One autotile shape: source quarters for top-left, top-right, bottom-left, bottom-right,
/// each as `(qx, qy)` in 16 px units inside the kind's block.
type Shape = [[u8; 2]; 4];

/// Floor autotile shapes (48). Shape bits 0..3 (for shapes 0..15) are missing diagonal
/// neighbours (TL, TR, BR, BL) which produce inner corners; higher shapes combine
/// missing orthogonal neighbours (edges / outer corners). Shape 47 is the isolated tile.
#[rustfmt::skip]
const FLOOR: [Shape; 48] = [
    [[2,4],[1,4],[2,3],[1,3]], [[2,0],[1,4],[2,3],[1,3]], [[2,4],[3,0],[2,3],[1,3]], [[2,0],[3,0],[2,3],[1,3]],
    [[2,4],[1,4],[2,3],[3,1]], [[2,0],[1,4],[2,3],[3,1]], [[2,4],[3,0],[2,3],[3,1]], [[2,0],[3,0],[2,3],[3,1]],
    [[2,4],[1,4],[2,1],[1,3]], [[2,0],[1,4],[2,1],[1,3]], [[2,4],[3,0],[2,1],[1,3]], [[2,0],[3,0],[2,1],[1,3]],
    [[2,4],[1,4],[2,1],[3,1]], [[2,0],[1,4],[2,1],[3,1]], [[2,4],[3,0],[2,1],[3,1]], [[2,0],[3,0],[2,1],[3,1]],
    // left edge
    [[0,4],[1,4],[0,3],[1,3]], [[0,4],[3,0],[0,3],[1,3]], [[0,4],[1,4],[0,3],[3,1]], [[0,4],[3,0],[0,3],[3,1]],
    // top edge
    [[2,2],[1,2],[2,3],[1,3]], [[2,2],[1,2],[2,3],[3,1]], [[2,2],[1,2],[2,1],[1,3]], [[2,2],[1,2],[2,1],[3,1]],
    // right edge
    [[2,4],[3,4],[2,3],[3,3]], [[2,4],[3,4],[2,1],[3,3]], [[2,0],[3,4],[2,3],[3,3]], [[2,0],[3,4],[2,1],[3,3]],
    // bottom edge
    [[2,4],[1,4],[2,5],[1,5]], [[2,0],[1,4],[2,5],[1,5]], [[2,4],[3,0],[2,5],[1,5]], [[2,0],[3,0],[2,5],[1,5]],
    // left+right, top+bottom
    [[0,4],[3,4],[0,3],[3,3]], [[2,2],[1,2],[2,5],[1,5]],
    // top-left outer corner
    [[0,2],[1,2],[0,3],[1,3]], [[0,2],[1,2],[0,3],[3,1]],
    // top-right outer corner
    [[2,2],[3,2],[2,3],[3,3]], [[2,2],[3,2],[2,1],[3,3]],
    // bottom-right outer corner
    [[2,4],[3,4],[2,5],[3,5]], [[2,0],[3,4],[2,5],[3,5]],
    // bottom-left outer corner
    [[0,4],[1,4],[0,5],[1,5]], [[0,4],[3,0],[0,5],[1,5]],
    // three edges
    [[0,2],[3,2],[0,3],[3,3]], [[0,2],[1,2],[0,5],[1,5]], [[0,4],[3,4],[0,5],[3,5]], [[2,2],[3,2],[2,5],[3,5]],
    // all four edges, isolated
    [[0,2],[3,2],[0,5],[3,5]], [[0,0],[1,0],[0,1],[1,1]],
];

/// Wall autotile shapes (16). Bit 1 = left edge, 2 = top edge, 4 = right edge, 8 = bottom edge.
#[rustfmt::skip]
const WALL: [Shape; 16] = [
    [[2,2],[1,2],[2,1],[1,1]], [[0,2],[1,2],[0,1],[1,1]], [[2,0],[1,0],[2,1],[1,1]], [[0,0],[1,0],[0,1],[1,1]],
    [[2,2],[3,2],[2,1],[3,1]], [[0,2],[3,2],[0,1],[3,1]], [[2,0],[3,0],[2,1],[3,1]], [[0,0],[3,0],[0,1],[3,1]],
    [[2,2],[1,2],[2,3],[1,3]], [[0,2],[1,2],[0,3],[1,3]], [[2,0],[1,0],[2,3],[1,3]], [[0,0],[1,0],[0,3],[1,3]],
    [[2,2],[3,2],[2,3],[3,3]], [[0,2],[3,2],[0,3],[3,3]], [[2,0],[3,0],[2,3],[3,3]], [[0,0],[3,0],[0,3],[3,3]],
];

/// Waterfall autotile shapes (4). Bit 1 = left edge, bit 2 = right edge.
#[rustfmt::skip]
const WATERFALL: [Shape; 4] = [
    [[2,0],[1,0],[2,1],[1,1]], [[0,0],[1,0],[0,1],[1,1]],
    [[2,0],[3,0],[2,1],[3,1]], [[0,0],[3,0],[0,1],[3,1]],
];

/// A4 block origin row (in tiles) for each of the 6 kind rows.
const A4_ROW_Y: [i32; 6] = [0, 3, 5, 8, 10, 13];

/// Visible rectangle in screen space, used for culling.
#[derive(Clone, Copy)]
struct View {
    w: f32,
    h: f32,
}

impl View {
    fn push(self, v: &mut Vec<TileQuad>, q: TileQuad) {
        let [x, y, w, h] = q.dst;
        if x < self.w && x + w > 0.0 && y < self.h && y + h > 0.0 {
            v.push(q);
        }
    }
}

fn flag_of(flags: &[i16], id: i32) -> i16 {
    usize::try_from(id)
        .ok()
        .and_then(|i| flags.get(i).copied())
        .unwrap_or(0)
}

/// Emits the quads for one (non-empty) tile id with its top-left at screen `(dx, dy)`.
fn emit_tile(id: i32, flags: &[i16], frame: i32, dx: f32, dy: f32, view: View, v: &mut Vec<TileQuad>) {
    let t = TILE as f32;
    if id <= 0 {
        return;
    }
    if id < ID_A5 {
        if id >= 1024 {
            return;
        }
        let n = id % 256;
        let sx = ((n / 128) * 8 + n % 8) * TILE;
        let sy = ((n % 128) / 8) * TILE;
        let sheet = SHEET_B + (id / 256) as u8;
        view.push(v, TileQuad { sheet, src: [sx as f32, sy as f32, t, t], dst: [dx, dy, t, t] });
        return;
    }
    if id < ID_A1 {
        let n = id - ID_A5;
        if n >= 128 {
            return;
        }
        let sx = (n % 8) * TILE;
        let sy = (n / 8) * TILE;
        view.push(v, TileQuad { sheet: SHEET_A5, src: [sx as f32, sy as f32, t, t], dst: [dx, dy, t, t] });
        return;
    }
    if id >= ID_MAX {
        return;
    }

    // Autotiles: find the sheet, block origin (bx, by in tiles) and shape table.
    let (sheet, base) = if id < ID_A2 {
        (SHEET_A1, ID_A1)
    } else if id < ID_A3 {
        (SHEET_A2, ID_A2)
    } else if id < ID_A4 {
        (SHEET_A3, ID_A3)
    } else {
        (SHEET_A4, ID_A4)
    };
    let kind = (id - base) / 48;
    let shape = ((id - base) % 48) as usize;
    let mut table: &[Shape] = &FLOOR;
    let mut counter = false;
    let (bx, by) = match sheet {
        SHEET_A1 => match kind {
            0 => (frame * 2, 0),
            1 => (frame * 2, 3),
            2 => (6, 0),
            3 => (6, 3),
            _ => {
                let tx = kind % 8;
                let ty = kind / 8;
                let bx = (tx / 4) * 8;
                let by = ty * 6 + ((tx / 2) % 2) * 3;
                if kind % 2 == 0 {
                    (bx + frame * 2, by)
                } else {
                    table = &WATERFALL;
                    (bx + 6, by + frame)
                }
            }
        },
        SHEET_A2 => {
            counter = flag_of(flags, id) & FLAG_COUNTER != 0;
            ((kind % 8) * 2, (kind / 8) * 3)
        }
        SHEET_A3 => {
            table = &WALL;
            ((kind % 8) * 2, (kind / 8) * 2)
        }
        _ => {
            let row = (kind / 8) as usize;
            if row % 2 == 1 {
                table = &WALL;
            }
            ((kind % 8) * 2, A4_ROW_Y[row])
        }
    };
    let Some(quarters) = table.get(shape) else {
        return;
    };
    let ox = (bx * TILE) as f32;
    let oy = (by * TILE) as f32;
    for (i, &[qx, qy]) in quarters.iter().enumerate() {
        let qdx = dx + (i % 2) as f32 * Q;
        let qdy = dy + (i / 2) as f32 * Q;
        let sx = ox + qx as f32 * Q;
        let sy = oy + qy as f32 * Q;
        if counter && (qy == 1 || qy == 5) {
            // Table-edge effect: the quarter shows the table's lower edge. Fill the quarter
            // with the matching plain table-top piece (row 3), then draw the top half of the
            // edge piece 8 px lower, so the edge appears to hang down by 8 px.
            let qx2 = if qy == 1 { [0u8, 3, 2, 1][qx as usize] } else { qx };
            let sx2 = ox + qx2 as f32 * Q;
            let sy2 = oy + 3.0 * Q;
            view.push(v, TileQuad { sheet, src: [sx2, sy2, Q, Q], dst: [qdx, qdy, Q, Q] });
            let h = Q / 2.0;
            view.push(v, TileQuad { sheet, src: [sx, sy, Q, h], dst: [qdx, qdy + h, Q, h] });
        } else {
            view.push(v, TileQuad { sheet, src: [sx, sy, Q, Q], dst: [qdx, qdy, Q, Q] });
        }
    }
}

/// [`build_with`] with no ground blend.
#[allow(clippy::too_many_arguments)]
pub fn build(map: &MapData, flags: &[i16], ox: f32, oy: f32, view_w: f32, view_h: f32, anim: u32, out: &mut Layers) {
    build_with(map, flags, ox, oy, view_w, view_h, anim, BuildOptions::default(), out);
}

/// Builds the quads covering a view of `view_w` x `view_h` pixels whose top-left is at
/// map pixel (ox, oy). The map repeats in both directions (coordinates wrap modulo the
/// map size), so any ox/oy is valid, including negative and fractional values.
/// `anim` is a counter that advances by 1 every 30 frames; A1 frame = anim % 3.
/// `out` is cleared first and reused to avoid allocation.
#[allow(clippy::too_many_arguments)]
pub fn build_with(
    map: &MapData,
    flags: &[i16],
    ox: f32,
    oy: f32,
    view_w: f32,
    view_h: f32,
    anim: u32,
    opts: BuildOptions,
    out: &mut Layers,
) {
    out.ground.clear();
    out.above.clear();
    out.ground_fx.clear();
    out.above_fx.clear();
    if map.xsize == 0 || map.ysize == 0 || map.zsize == 0 || !(view_w > 0.0 && view_h > 0.0) {
        return;
    }
    if !ox.is_finite() || !oy.is_finite() {
        return;
    }
    let view = View { w: view_w, h: view_h };
    let frame = (anim % 3) as i32;
    let t = TILE as f64;
    let (oxd, oyd) = (ox as f64, oy as f64);
    let c0 = (oxd / t).floor() as i64;
    let c1 = ((oxd + view_w as f64) / t).ceil() as i64; // exclusive
    let r0 = (oyd / t).floor() as i64;
    let r1 = ((oyd + view_h as f64) / t).ceil() as i64; // exclusive
    let xs = map.xsize as i64;
    let ys = map.ysize as i64;
    // Screen position computed in f64 from the integer cell so neighbouring tiles share
    // exactly the same edge value.
    let cell = |c: i64, r: i64| -> (usize, usize, f32, f32) {
        (
            c.rem_euclid(xs) as usize,
            r.rem_euclid(ys) as usize,
            (c as f64 * t - oxd) as f32,
            (r as f64 * t - oyd) as f32,
        )
    };

    let fx_at = |c: i64, r: i64, mx: usize, my: usize, kind: FxKind, id: i32, dx: f32, dy: f32, q: &TileQuad| TileFx {
        kind,
        id,
        cell: [mx as u32, my as u32],
        world: [(c * TILE as i64) as f32, (r * TILE as i64) as f32],
        local: [q.dst[0] - dx, q.dst[1] - dy],
    };
    // Passes in draw order: layer 0, ground blend, layer 1, shadows, layer 2.
    for pass in 0..5 {
        for r in r0..r1 {
            for c in c0..c1 {
                let (mx, my, dx, dy) = cell(c, r);
                if pass == 1 {
                    if opts.blend_ground {
                        for (d, k, low) in blend_sources(map, flags, mx, my) {
                            let id = k;
                            let start = out.ground.len();
                            emit_tile(id, flags, 0, dx, dy, view, &mut out.ground);
                            for i in start..out.ground.len() {
                                let q = out.ground[i];
                                out.ground_fx.push(fx_at(c, r, mx, my, FxKind::Blend(d.0, d.1, low), id, dx, dy, &q));
                            }
                        }
                    }
                    continue;
                }
                if pass == 3 {
                    let bits = map.get(mx, my, 3) & 0x0f;
                    for i in 0..4 {
                        if bits & (1 << i) != 0 {
                            let q = TileQuad {
                                sheet: SHADOW,
                                src: [0.0; 4],
                                dst: [dx + (i % 2) as f32 * Q, dy + (i / 2) as f32 * Q, Q, Q],
                            };
                            view.push(&mut out.ground, q);
                        }
                    }
                    while out.ground_fx.len() < out.ground.len() {
                        out.ground_fx.push(TileFx { cell: [mx as u32, my as u32], ..Default::default() });
                    }
                    continue;
                }
                let z = match pass {
                    0 => 0,
                    2 => 1,
                    _ => 2,
                };
                let id = map.get(mx, my, z) as i32;
                if id <= 0 {
                    continue;
                }
                let kind = if (0..1024).contains(&id) && z > 0 {
                    FxKind::Object
                } else if (ID_A1..ID_A2).contains(&id) {
                    FxKind::Water
                } else {
                    FxKind::None
                };
                let (target, fx) = if flag_of(flags, id) & FLAG_STAR != 0 {
                    (&mut out.above, &mut out.above_fx)
                } else {
                    (&mut out.ground, &mut out.ground_fx)
                };
                emit_tile(id, flags, frame, dx, dy, view, target);
                for q in &target[fx.len()..] {
                    fx.push(fx_at(c, r, mx, my, kind, id, dx, dy, q));
                }
            }
        }
    }
}

/// The floor material of a layer-0 tile, if it takes part in the ground
/// blend, as the tile id that draws its plain middle: an A2 autotile that
/// is not a counter (its shape-0 id), or a passable A5 tile (itself).
fn blend_kind(flags: &[i16], id: i32) -> Option<i32> {
    if (ID_A2..ID_A3).contains(&id) && flag_of(flags, id) & FLAG_COUNTER == 0 {
        return Some(ID_A2 + (id - ID_A2) / 48 * 48);
    }
    if (ID_A5..ID_A5 + 128).contains(&id) && flag_of(flags, id) & 0x0f == 0 {
        return Some(id);
    }
    None
}

/// The eight neighbours, orthogonal first.
const AROUND: [(i8, i8); 8] = [(0, -1), (1, 0), (0, 1), (-1, 0), (-1, -1), (1, -1), (1, 1), (-1, 1)];

fn neighbour(map: &MapData, mx: usize, my: usize, d: (i8, i8)) -> i32 {
    let x = (mx as i64 + d.0 as i64).rem_euclid(map.xsize as i64) as usize;
    let y = (my as i64 + d.1 as i64).rem_euclid(map.ysize as i64) as usize;
    map.get(x, y, 0) as i32
}

/// The neighbours of a layer-0 cell whose floor kind differs from its own,
/// with that kind: an orthogonal neighbour always, a diagonal one only when
/// both cells beside that corner share this cell's kind (otherwise the
/// edges already bring it in).
fn blend_sources(map: &MapData, flags: &[i16], mx: usize, my: usize) -> Vec<((i8, i8), i32, bool)> {
    let Some(own) = blend_kind(flags, map.get(mx, my, 0) as i32) else { return Vec::new() };
    let kind_at = |d| blend_kind(flags, neighbour(map, mx, my, d));
    let mut out = Vec::new();
    for &d in &AROUND {
        let Some(k) = kind_at(d) else { continue };
        if k == own {
            continue;
        }
        if d.0 != 0 && d.1 != 0 && (kind_at((d.0, 0)) != Some(own) || kind_at((0, d.1)) != Some(own)) {
            continue;
        }
        out.push((d, k, own < k));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(id: i32, flags: &[i16], frame: i32) -> Vec<TileQuad> {
        let mut v = Vec::new();
        emit_tile(id, flags, frame, 0.0, 0.0, View { w: 1e9, h: 1e9 }, &mut v);
        v
    }

    struct Map {
        w: usize,
        h: usize,
        data: Vec<i16>,
    }

    impl Map {
        fn new(w: usize, h: usize) -> Self {
            Map { w, h, data: vec![0; w * h * 4] }
        }
        fn set(&mut self, x: usize, y: usize, z: usize, v: i16) {
            self.data[x + self.w * (y + self.h * z)] = v;
        }
        fn view(&self) -> MapData<'_> {
            MapData { xsize: self.w, ysize: self.h, zsize: 4, data: &self.data }
        }
    }

    #[test]
    fn effects_line_up_with_quads_and_floors_blend() {
        // Grass (A5 tile 16) with a dirt cell (A5 17) in the middle, a
        // plant (B tile 5) on layer 1 and water (A1) in a corner.
        let mut m = Map::new(3, 3);
        for y in 0..3 {
            for x in 0..3 {
                m.set(x, y, 0, (ID_A5 + 16) as i16);
            }
        }
        m.set(1, 1, 0, (ID_A5 + 17) as i16);
        m.set(0, 0, 1, 5);
        m.set(2, 2, 0, ID_A1 as i16);
        let flags = vec![0i16; 8192];
        let mut out = Layers::default();
        build_with(&m.view(), &flags, 0.0, 0.0, 96.0, 96.0, 0, BuildOptions { blend_ground: true }, &mut out);
        assert_eq!(out.ground.len(), out.ground_fx.len());
        assert_eq!(out.above.len(), out.above_fx.len());
        let kinds: Vec<FxKind> = out.ground_fx.iter().map(|f| f.kind).collect();
        assert!(kinds.contains(&FxKind::Object));
        assert!(kinds.contains(&FxKind::Water));
        // The dirt cell takes grass from its four sides; the grass cells
        // beside it take dirt. Each pair agrees on which side is "low".
        let dirt: Vec<_> = out.ground_fx.iter().filter(|f| f.cell == [1, 1] && matches!(f.kind, FxKind::Blend(..))).collect();
        assert_eq!(dirt.len(), 4);
        assert!(dirt.iter().all(|f| matches!(f.kind, FxKind::Blend(_, _, false)) && f.id == ID_A5 + 16));
        let west = out.ground_fx.iter().find(|f| f.cell == [0, 1] && matches!(f.kind, FxKind::Blend(..))).unwrap();
        assert_eq!(west.kind, FxKind::Blend(1, 0, true));
        assert_eq!(west.id, ID_A5 + 17);
        // Water does not blend, and without the option nothing does.
        assert!(!out.ground_fx.iter().any(|f| f.cell == [2, 2] && matches!(f.kind, FxKind::Blend(..))));
        build(&m.view(), &flags, 0.0, 0.0, 96.0, 96.0, 0, &mut out);
        assert!(!out.ground_fx.iter().any(|f| matches!(f.kind, FxKind::Blend(..))));
        assert_eq!(out.ground.len(), out.ground_fx.len());
    }

    fn sorted(mut v: Vec<TileQuad>) -> Vec<TileQuad> {
        v.sort_by(|a, b| {
            (a.dst[1], a.dst[0], a.sheet, a.src[0], a.src[1])
                .partial_cmp(&(b.dst[1], b.dst[0], b.sheet, b.src[0], b.src[1]))
                .unwrap()
        });
        v
    }

    #[test]
    fn b_to_e_mapping() {
        let cases = [
            (1, 5u8, 32.0, 0.0),
            (7, 5, 224.0, 0.0),
            (8, 5, 0.0, 32.0),
            (127, 5, 224.0, 480.0),
            (128, 5, 256.0, 0.0),
            (255, 5, 480.0, 480.0),
            (256, 6, 0.0, 0.0),
            (256 + 130, 6, 320.0, 0.0),
            (512 + 9, 7, 32.0, 32.0),
            (1023, 8, 480.0, 480.0),
        ];
        for (id, sheet, sx, sy) in cases {
            let v = one(id, &[], 0);
            assert_eq!(v.len(), 1, "id {id}");
            assert_eq!(v[0].sheet, sheet, "id {id}");
            assert_eq!(v[0].src, [sx, sy, 32.0, 32.0], "id {id}");
            assert_eq!(v[0].dst, [0.0, 0.0, 32.0, 32.0]);
        }
    }

    #[test]
    fn a5_mapping() {
        let v = one(1536, &[], 0);
        assert_eq!((v[0].sheet, v[0].src), (4, [0.0, 0.0, 32.0, 32.0]));
        let v = one(1536 + 7, &[], 0);
        assert_eq!(v[0].src, [224.0, 0.0, 32.0, 32.0]);
        let v = one(1536 + 8, &[], 0);
        assert_eq!(v[0].src, [0.0, 32.0, 32.0, 32.0]);
        let v = one(1663, &[], 0);
        assert_eq!((v[0].sheet, v[0].src), (4, [224.0, 480.0, 32.0, 32.0]));
    }

    #[test]
    fn gaps_draw_nothing() {
        for id in [1024, 1535, 1664, 2047, 8192, -5] {
            assert!(one(id, &[], 0).is_empty(), "id {id}");
        }
    }

    #[test]
    fn a2_surrounded_shape() {
        // A2 kind 9: block at tile (2, 3) => pixel (64, 96), 64x96 px.
        let kind = 9;
        let id = ID_A2 + kind * 48;
        let v = one(id, &[], 0);
        assert_eq!(v.len(), 4);
        let (bx, by) = (64.0, 96.0);
        for (i, q) in v.iter().enumerate() {
            assert_eq!(q.sheet, SHEET_A2);
            assert_eq!(&q.src[2..], &[16.0, 16.0]);
            assert!(q.src[0] >= bx && q.src[0] + 16.0 <= bx + 64.0);
            // Fully surrounded uses the centre of the lower 2x2 patch.
            assert!(q.src[1] >= by + 32.0 && q.src[1] + 16.0 <= by + 96.0);
            assert_eq!(q.dst, [(i % 2) as f32 * 16.0, (i / 2) as f32 * 16.0, 16.0, 16.0]);
        }
        // Shape 47 (isolated) is the block's top-left tile.
        let v = one(id + 47, &[], 0);
        let srcs: Vec<_> = v.iter().map(|q| [q.src[0], q.src[1]]).collect();
        assert_eq!(srcs, vec![[64.0, 96.0], [80.0, 96.0], [64.0, 112.0], [80.0, 112.0]]);
    }

    #[test]
    fn a3_a4_blocks() {
        // A3 kind 10: (2*2, 1*2) tiles, wall shape 15 = four corners.
        let v = one(ID_A3 + 10 * 48 + 15, &[], 0);
        let srcs: Vec<_> = v.iter().map(|q| (q.sheet, q.src[0], q.src[1])).collect();
        assert_eq!(srcs, vec![(2, 128.0, 64.0), (2, 176.0, 64.0), (2, 128.0, 112.0), (2, 176.0, 112.0)]);
        // A3 shapes >= 16 do not exist.
        assert!(one(ID_A3 + 16, &[], 0).is_empty());
        // A4 kind 8 (row 1, wall): block y = 3 tiles.
        let v = one(ID_A4 + 8 * 48 + 15, &[], 0);
        assert_eq!((v[0].sheet, v[0].src[0], v[0].src[1]), (3, 0.0, 96.0));
        assert_eq!(v[3].src[1], 96.0 + 48.0);
        // A4 kind 47 (row 5, wall): block (14, 13) tiles, bottom-right corner at 15*32+16.
        let v = one(ID_A4 + 47 * 48 + 15, &[], 0);
        assert_eq!((v[3].src[0], v[3].src[1]), (14.0 * 32.0 + 48.0, 13.0 * 32.0 + 48.0));
        assert!(v[3].src[1] + 16.0 <= 480.0);
        // A4 kind 16 (row 2, floor): block y = 5 tiles; isolated shape at block top-left.
        let v = one(ID_A4 + 16 * 48 + 47, &[], 0);
        assert_eq!((v[0].src[0], v[0].src[1]), (0.0, 160.0));
        // Last A4 floor kind 39, shape 46 bottom-right corner lies inside 480.
        let v = one(ID_A4 + 39 * 48 + 46, &[], 0);
        assert!(v[3].src[1] + 16.0 <= 480.0 && v[3].src[0] + 16.0 <= 512.0);
    }

    #[test]
    fn a1_animation() {
        // Kind 0 (sea): shifts 64 px per frame horizontally.
        for kind in [0, 1, 4, 8, 14] {
            let id = ID_A1 + kind * 48;
            let f0 = one(id, &[], 0);
            for f in 1..3 {
                let ff = one(id, &[], f);
                for (a, b) in f0.iter().zip(&ff) {
                    assert_eq!(b.src[0] - a.src[0], 64.0 * f as f32, "kind {kind}");
                    assert_eq!(b.src[1], a.src[1]);
                }
            }
        }
        // Kinds 2 and 3 are static.
        for kind in [2, 3] {
            let id = ID_A1 + kind * 48;
            assert_eq!(one(id, &[], 0), one(id, &[], 1));
            assert_eq!(one(id, &[], 0), one(id, &[], 2));
        }
        // Frame comes from anim % 3 in build().
        let mut m = Map::new(2, 2);
        m.set(0, 0, 0, ID_A1 as i16);
        let mut out = Layers::default();
        build(&m.view(), &[], 0.0, 0.0, 32.0, 32.0, 4, &mut out);
        assert_eq!(out.ground, one(ID_A1, &[], 1));
    }

    #[test]
    fn a1_waterfall() {
        // Kind 5: block at (14, 0) tiles; shape 0 = centre quarters (qx 1..2).
        let id = ID_A1 + 5 * 48;
        let f0 = one(id, &[], 0);
        assert_eq!(f0.len(), 4);
        assert_eq!((f0[0].src[0], f0[0].src[1]), (14.0 * 32.0 + 32.0, 0.0));
        for f in 1..3 {
            let ff = one(id, &[], f);
            for (a, b) in f0.iter().zip(&ff) {
                assert_eq!(b.src[0], a.src[0]);
                assert_eq!(b.src[1] - a.src[1], 32.0 * f as f32);
            }
        }
        // Kind 15 frame 2 stays inside the 512x384 sheet.
        for q in one(ID_A1 + 15 * 48 + 3, &[], 2) {
            assert!(q.src[0] + 16.0 <= 512.0 && q.src[1] + 16.0 <= 384.0);
        }
        // Waterfall shapes beyond 3 do not exist.
        assert!(one(id + 4, &[], 0).is_empty());
    }

    #[test]
    fn all_autotiles_inside_sheets() {
        let sizes = [(512.0, 384.0), (512.0, 384.0), (512.0, 256.0), (512.0, 480.0)];
        for id in ID_A1..ID_MAX {
            for f in 0..3 {
                for q in one(id, &[0x80; 8192], f) {
                    let (w, h) = sizes[q.sheet as usize];
                    assert!(q.src[0] >= 0.0 && q.src[0] + q.src[2] <= w, "id {id}");
                    assert!(q.src[1] >= 0.0 && q.src[1] + q.src[3] <= h, "id {id}");
                }
            }
        }
    }

    #[test]
    fn counter_tiles() {
        let mut flags = vec![0i16; 8192];
        // A2 kind 0, shape 28 (bottom edge): BL/BR quarters come from row 5.
        let id = ID_A2 + 28;
        flags[id as usize] = 0x80;
        let plain = one(id, &[], 0);
        let table = one(id, &flags, 0);
        assert_eq!(plain.len(), 4);
        assert_eq!(table.len(), 6);
        // Top quarters unchanged.
        assert_eq!(&table[..2], &plain[..2]);
        // Bottom-left: row-3 fill then the top half of the edge, 8 px lower.
        assert_eq!(table[2].src, [32.0, 48.0, 16.0, 16.0]);
        assert_eq!(table[2].dst, [0.0, 16.0, 16.0, 16.0]);
        assert_eq!(table[3].src, [32.0, 80.0, 16.0, 8.0]);
        assert_eq!(table[3].dst, [0.0, 24.0, 16.0, 8.0]);
    }

    #[test]
    fn star_tiles_go_above() {
        let mut m = Map::new(4, 4);
        m.set(1, 1, 2, 5);
        m.set(2, 1, 2, 6);
        let mut flags = vec![0i16; 16];
        flags[5] = 0x10;
        let mut out = Layers::default();
        build(&m.view(), &flags, 0.0, 0.0, 128.0, 128.0, 0, &mut out);
        assert_eq!(out.above.len(), 1);
        assert_eq!(out.above[0].dst, [32.0, 32.0, 32.0, 32.0]);
        assert_eq!(out.ground.len(), 1);
        assert_eq!(out.ground[0].dst, [64.0, 32.0, 32.0, 32.0]);
        // Missing flag counts as 0.
        m.set(3, 3, 2, 900);
        build(&m.view(), &flags, 0.0, 0.0, 128.0, 128.0, 0, &mut out);
        assert_eq!(out.ground.len(), 2);
    }

    #[test]
    fn shadows_and_draw_order() {
        let mut m = Map::new(3, 3);
        m.set(1, 1, 0, 1536);
        m.set(1, 1, 2, 3);
        m.set(1, 1, 3, 0b1001 | (7 << 8)); // TL + BR, region 7
        let mut out = Layers::default();
        build(&m.view(), &[], 0.0, 0.0, 96.0, 96.0, 0, &mut out);
        let sheets: Vec<u8> = out.ground.iter().map(|q| q.sheet).collect();
        assert_eq!(sheets, vec![4, SHADOW, SHADOW, 5]);
        assert_eq!(out.ground[1].dst, [32.0, 32.0, 16.0, 16.0]);
        assert_eq!(out.ground[2].dst, [48.0, 48.0, 16.0, 16.0]);
        // Each bit maps to its quarter.
        for (bit, (x, y)) in [(1, (32.0, 32.0)), (2, (48.0, 32.0)), (4, (32.0, 48.0)), (8, (48.0, 48.0))] {
            m.set(1, 1, 3, bit);
            build(&m.view(), &[], 0.0, 0.0, 96.0, 96.0, 0, &mut out);
            let s: Vec<_> = out.ground.iter().filter(|q| q.sheet == SHADOW).collect();
            assert_eq!(s.len(), 1);
            assert_eq!(s[0].dst, [x, y, 16.0, 16.0]);
        }
    }

    fn filled(w: usize, h: usize) -> Map {
        let mut m = Map::new(w, h);
        for y in 0..h {
            for x in 0..w {
                m.set(x, y, 0, (1536 + (x + y * w) % 128) as i16);
                m.set(x, y, 2, ((x * 7 + y * 3) % 1023 + 1) as i16);
            }
        }
        m
    }

    #[test]
    fn wrapping() {
        let m = filled(5, 4);
        let mut a = Layers::default();
        let mut b = Layers::default();
        let (w, h) = (100.0, 70.0);
        let (mw, mh) = (5.0 * 32.0, 4.0 * 32.0);
        for (ox, oy) in [(10.5, 3.25), (0.0, 0.0), (37.0, 100.0)] {
            build(&m.view(), &[], ox, oy, w, h, 0, &mut a);
            for (dx, dy) in [(-mw, 0.0), (mw, -mh), (3.0 * mw, 2.0 * mh), (-7.0 * mw, -3.0 * mh)] {
                build(&m.view(), &[], ox + dx, oy + dy, w, h, 0, &mut b);
                assert_eq!(sorted(a.ground.clone()), sorted(b.ground.clone()));
                assert_eq!(sorted(a.above.clone()), sorted(b.above.clone()));
            }
        }
        // A view larger than the map repeats it.
        build(&m.view(), &[], -1.0, 0.0, 2.0 * mw, mh, 0, &mut a);
        assert!(a.ground.iter().any(|q| q.dst[0] == -31.0));
        assert!(a.ground.iter().any(|q| q.dst[0] == mw + 1.0));
    }

    #[test]
    fn fractional_edges_shared() {
        let m = filled(4, 4);
        let mut out = Layers::default();
        build(&m.view(), &[], 13.37, -7.6, 100.0, 100.0, 0, &mut out);
        let xs: Vec<f32> = out.ground.iter().filter(|q| q.sheet == 4).map(|q| q.dst[0]).collect();
        let mut uniq = xs.clone();
        uniq.sort_by(|a, b| a.partial_cmp(b).unwrap());
        uniq.dedup();
        // Positions are exactly col*32 - ox (computed in f64, rounded once).
        let ox = 13.37f32 as f64;
        let expect: Vec<f32> = (0..4).map(|c| (c as f64 * 32.0 - ox) as f32).collect();
        assert_eq!(uniq, expect);
    }

    #[test]
    fn view_culling() {
        let m = filled(200, 150);
        let mut out = Layers::default();
        build(&m.view(), &[], 0.0, 0.0, 544.0, 416.0, 0, &mut out);
        // Two populated single-quad layers, 17x13 tiles exactly aligned.
        assert_eq!(out.ground.len(), 2 * 17 * 13);
        build(&m.view(), &[], 1000.5, 777.25, 544.0, 416.0, 0, &mut out);
        assert_eq!(out.ground.len(), 2 * 18 * 14);
        for q in &out.ground {
            assert!(q.dst[0] < 544.0 && q.dst[0] + q.dst[2] > 0.0);
            assert!(q.dst[1] < 416.0 && q.dst[1] + q.dst[3] > 0.0);
        }
    }

    #[test]
    fn empty_inputs() {
        let mut out = Layers::default();
        out.ground.push(TileQuad { sheet: 0, src: [0.0; 4], dst: [0.0; 4] });
        let m = MapData { xsize: 0, ysize: 0, zsize: 4, data: &[] };
        build(&m, &[], 0.0, 0.0, 544.0, 416.0, 0, &mut out);
        assert!(out.ground.is_empty() && out.above.is_empty());
    }
}
