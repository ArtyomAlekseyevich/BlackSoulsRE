//! Autotile shapes for painting: which of a kind's 48 (floor), 16 (wall)
//! or 4 (waterfall) shapes a cell needs, given which of its eight
//! neighbours hold the same kind.
//!
//! The renderer (`rgx_tilemap`) maps a shape index to four source quarters
//! of the kind's block. Painting needs the inverse. Rather than keep a
//! second hand-made table, the shape is found by working out which quarter
//! piece each corner of the cell needs (centre, edge, outer corner or inner
//! corner of the block) and looking that quarter list up in the same shape
//! tables the renderer uses (copied below; a test checks they still match
//! the renderer's output for every id).
//!
//! Tile ids: autotiles occupy 2048..8192 in runs of 48 per kind, so a
//! "global kind" `(id - 2048) / 48` (0..128) identifies a kind across the
//! A1..A4 sheets: 0..16 are A1, 16..48 A2, 48..80 A3 and 80..128 A4.

/// First autotile id (A1 kind 0, shape 0).
pub const AUTOTILE_START: i16 = 2048;
/// One past the last autotile id.
pub const AUTOTILE_END: i16 = 8192;
/// Number of global autotile kinds.
pub const KINDS: u16 = 128;

/// Which shape table a kind uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Floor,
    Wall,
    Waterfall,
}

type Quarters = [[u8; 2]; 4];

// The three tables below are the same data as `rgx_tilemap`'s private
// FLOOR / WALL / WATERFALL tables: for each shape, the (qx, qy) block
// quarter drawn at top-left, top-right, bottom-left, bottom-right.
#[rustfmt::skip]
const FLOOR: [Quarters; 48] = [
    [[2,4],[1,4],[2,3],[1,3]], [[2,0],[1,4],[2,3],[1,3]], [[2,4],[3,0],[2,3],[1,3]], [[2,0],[3,0],[2,3],[1,3]],
    [[2,4],[1,4],[2,3],[3,1]], [[2,0],[1,4],[2,3],[3,1]], [[2,4],[3,0],[2,3],[3,1]], [[2,0],[3,0],[2,3],[3,1]],
    [[2,4],[1,4],[2,1],[1,3]], [[2,0],[1,4],[2,1],[1,3]], [[2,4],[3,0],[2,1],[1,3]], [[2,0],[3,0],[2,1],[1,3]],
    [[2,4],[1,4],[2,1],[3,1]], [[2,0],[1,4],[2,1],[3,1]], [[2,4],[3,0],[2,1],[3,1]], [[2,0],[3,0],[2,1],[3,1]],
    [[0,4],[1,4],[0,3],[1,3]], [[0,4],[3,0],[0,3],[1,3]], [[0,4],[1,4],[0,3],[3,1]], [[0,4],[3,0],[0,3],[3,1]],
    [[2,2],[1,2],[2,3],[1,3]], [[2,2],[1,2],[2,3],[3,1]], [[2,2],[1,2],[2,1],[1,3]], [[2,2],[1,2],[2,1],[3,1]],
    [[2,4],[3,4],[2,3],[3,3]], [[2,4],[3,4],[2,1],[3,3]], [[2,0],[3,4],[2,3],[3,3]], [[2,0],[3,4],[2,1],[3,3]],
    [[2,4],[1,4],[2,5],[1,5]], [[2,0],[1,4],[2,5],[1,5]], [[2,4],[3,0],[2,5],[1,5]], [[2,0],[3,0],[2,5],[1,5]],
    [[0,4],[3,4],[0,3],[3,3]], [[2,2],[1,2],[2,5],[1,5]],
    [[0,2],[1,2],[0,3],[1,3]], [[0,2],[1,2],[0,3],[3,1]],
    [[2,2],[3,2],[2,3],[3,3]], [[2,2],[3,2],[2,1],[3,3]],
    [[2,4],[3,4],[2,5],[3,5]], [[2,0],[3,4],[2,5],[3,5]],
    [[0,4],[1,4],[0,5],[1,5]], [[0,4],[3,0],[0,5],[1,5]],
    [[0,2],[3,2],[0,3],[3,3]], [[0,2],[1,2],[0,5],[1,5]], [[0,4],[3,4],[0,5],[3,5]], [[2,2],[3,2],[2,5],[3,5]],
    [[0,2],[3,2],[0,5],[3,5]], [[0,0],[1,0],[0,1],[1,1]],
];

#[rustfmt::skip]
const WALL: [Quarters; 16] = [
    [[2,2],[1,2],[2,1],[1,1]], [[0,2],[1,2],[0,1],[1,1]], [[2,0],[1,0],[2,1],[1,1]], [[0,0],[1,0],[0,1],[1,1]],
    [[2,2],[3,2],[2,1],[3,1]], [[0,2],[3,2],[0,1],[3,1]], [[2,0],[3,0],[2,1],[3,1]], [[0,0],[3,0],[0,1],[3,1]],
    [[2,2],[1,2],[2,3],[1,3]], [[0,2],[1,2],[0,3],[1,3]], [[2,0],[1,0],[2,3],[1,3]], [[0,0],[1,0],[0,3],[1,3]],
    [[2,2],[3,2],[2,3],[3,3]], [[0,2],[3,2],[0,3],[3,3]], [[2,0],[3,0],[2,3],[3,3]], [[0,0],[3,0],[0,3],[3,3]],
];

#[rustfmt::skip]
const WATERFALL: [Quarters; 4] = [
    [[2,0],[1,0],[2,1],[1,1]], [[0,0],[1,0],[0,1],[1,1]],
    [[2,0],[3,0],[2,1],[3,1]], [[0,0],[3,0],[0,1],[3,1]],
];

/// Neighbour slots, in reading order around the cell.
pub const TL: usize = 0;
pub const T: usize = 1;
pub const TR: usize = 2;
pub const L: usize = 3;
pub const R: usize = 4;
pub const BL: usize = 5;
pub const B: usize = 6;
pub const BR: usize = 7;
/// (dx, dy) of each neighbour slot.
pub const OFFSETS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];

/// Global kind of an autotile id, or `None` for other ids.
pub fn kind_of(id: i16) -> Option<u16> {
    (AUTOTILE_START..AUTOTILE_END).contains(&id).then(|| ((id - AUTOTILE_START) / 48) as u16)
}

/// Shape-0 id of a global kind.
pub fn kind_base(kind: u16) -> i16 {
    AUTOTILE_START + (kind.min(KINDS - 1) as i16) * 48
}

/// Shape table a global kind uses, following the sheet layouts documented
/// in `rgx_tilemap`: A1 kinds 0-3 and even kinds are floors, odd A1 kinds
/// from 5 up are waterfalls; A2 is all floors; A3 is all walls; A4 rows
/// alternate floor (even rows) and wall (odd rows).
pub fn style_of(kind: u16) -> Style {
    match kind {
        0..=3 => Style::Floor,
        4..=15 if kind % 2 == 1 => Style::Waterfall,
        4..=15 => Style::Floor,
        16..=47 => Style::Floor,
        48..=79 => Style::Wall,
        _ => {
            if ((kind - 80) / 8) % 2 == 1 {
                Style::Wall
            } else {
                Style::Floor
            }
        }
    }
}

/// The shape a kind shows in the palette (the isolated or whole-block look).
pub fn icon_shape(style: Style) -> i16 {
    match style {
        Style::Floor => 47,
        Style::Wall => 15,
        Style::Waterfall => 3,
    }
}

/// Which block quarter one corner of a cell needs. `q` is the corner
/// (0 TL, 1 TR, 2 BL, 3 BR); `same` says which neighbours match.
fn quarter(style: Style, q: usize, same: &[bool; 8]) -> [u8; 2] {
    let left = q.is_multiple_of(2);
    let top = q < 2;
    let h_open = !same[if left { L } else { R }];
    let v_open = !same[if top { T } else { B }];
    let diag = [TL, TR, BL, BR][q];
    let qx = match (h_open, left) {
        (true, true) => 0,
        (true, false) => 3,
        (false, true) => 2,
        (false, false) => 1,
    };
    match style {
        Style::Floor => {
            if !h_open && !v_open && !same[diag] {
                // Inner corners live in the block's top-right tile.
                return [[2, 0], [3, 0], [2, 1], [3, 1]][q];
            }
            let qy = match (v_open, top) {
                (true, true) => 2,
                (true, false) => 5,
                (false, true) => 4,
                (false, false) => 3,
            };
            [qx, qy]
        }
        Style::Wall => {
            let qy = match (v_open, top) {
                (true, true) => 0,
                (true, false) => 3,
                (false, true) => 2,
                (false, false) => 1,
            };
            [qx, qy]
        }
        // A waterfall strip is one tile tall: only left/right matter.
        Style::Waterfall => [qx, if top { 0 } else { 1 }],
    }
}

/// Shape index for a cell of `style` whose neighbours match per `same`
/// (indexed by the slot constants above).
pub fn shape_for(style: Style, same: &[bool; 8]) -> u8 {
    let want: Quarters = std::array::from_fn(|q| quarter(style, q, same));
    // Floor shape 47 duplicates 46's look as the palette icon; never pick it.
    let table: &[Quarters] = match style {
        Style::Floor => &FLOOR[..47],
        Style::Wall => &WALL,
        Style::Waterfall => &WATERFALL,
    };
    table.iter().position(|s| *s == want).unwrap_or(0) as u8
}

/// The id a cell holding `kind` should have, given a lookup of the kind at
/// any neighbouring position (`None` = outside the map, which counts as
/// the same kind).
pub fn id_for(kind: u16, neighbour_kind: impl Fn(i32, i32) -> Option<Option<u16>>) -> i16 {
    let style = style_of(kind);
    let same: [bool; 8] = std::array::from_fn(|i| {
        let (dx, dy) = OFFSETS[i];
        match neighbour_kind(dx, dy) {
            None => true,
            Some(k) => k == Some(kind),
        }
    });
    kind_base(kind) + shape_for(style, &same) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_tilemap::{build, Layers, MapData};

    fn all(v: bool) -> [bool; 8] {
        [v; 8]
    }

    #[test]
    fn floor_shapes() {
        assert_eq!(shape_for(Style::Floor, &all(true)), 0, "full interior");
        assert_eq!(shape_for(Style::Floor, &all(false)), 46, "isolated");
        // Inner corners: only a diagonal missing.
        for (slot, shape) in [(TL, 1), (TR, 2), (BR, 4), (BL, 8)] {
            let mut s = all(true);
            s[slot] = false;
            assert_eq!(shape_for(Style::Floor, &s), shape, "inner corner {slot}");
        }
        let mut s = all(true);
        s[TL] = false;
        s[BR] = false;
        assert_eq!(shape_for(Style::Floor, &s), 5);
        // Edges.
        for (slot, shape) in [(L, 16), (T, 20), (R, 24), (B, 28)] {
            let mut s = all(true);
            s[slot] = false;
            assert_eq!(shape_for(Style::Floor, &s), shape, "edge {slot}");
        }
        // Left edge with the right-side diagonals missing too.
        let mut s = all(true);
        s[L] = false;
        s[TR] = false;
        s[BR] = false;
        assert_eq!(shape_for(Style::Floor, &s), 19);
        // A missing diagonal behind an open edge does not matter.
        let mut s = all(true);
        s[L] = false;
        s[TL] = false;
        s[BL] = false;
        assert_eq!(shape_for(Style::Floor, &s), 16);
        // Outer corners and corridors.
        let mut s = all(true);
        s[L] = false;
        s[T] = false;
        assert_eq!(shape_for(Style::Floor, &s), 34);
        let mut s = all(true);
        s[R] = false;
        s[B] = false;
        assert_eq!(shape_for(Style::Floor, &s), 38);
        let mut s = all(true);
        s[L] = false;
        s[R] = false;
        assert_eq!(shape_for(Style::Floor, &s), 32);
        let mut s = all(false);
        s[B] = true;
        assert_eq!(shape_for(Style::Floor, &s), 42, "open on three sides, joined below");
    }

    #[test]
    fn every_floor_shape_is_reachable() {
        let mut seen = [false; 48];
        for mask in 0u32..256 {
            let s: [bool; 8] = std::array::from_fn(|i| mask & (1 << i) != 0);
            seen[shape_for(Style::Floor, &s) as usize] = true;
        }
        assert!(seen[..47].iter().all(|&b| b));
        assert!(!seen[47]);
    }

    #[test]
    fn wall_and_waterfall_shapes() {
        assert_eq!(shape_for(Style::Wall, &all(true)), 0);
        assert_eq!(shape_for(Style::Wall, &all(false)), 15);
        // Bit 1 left, 2 top, 4 right, 8 bottom; diagonals never matter.
        for (slot, shape) in [(L, 1), (T, 2), (R, 4), (B, 8)] {
            let mut s = all(true);
            s[slot] = false;
            s[TL] = false;
            assert_eq!(shape_for(Style::Wall, &s), shape);
        }
        assert_eq!(shape_for(Style::Waterfall, &all(true)), 0);
        assert_eq!(shape_for(Style::Waterfall, &all(false)), 3);
        let mut s = all(true);
        s[L] = false;
        s[T] = false;
        s[B] = false;
        assert_eq!(shape_for(Style::Waterfall, &s), 1);
        let mut s = all(true);
        s[R] = false;
        assert_eq!(shape_for(Style::Waterfall, &s), 2);
    }

    #[test]
    fn kinds_and_styles() {
        assert_eq!(kind_of(2047), None);
        assert_eq!(kind_of(2048), Some(0));
        assert_eq!(kind_of(2816 + 47), Some(16));
        assert_eq!(kind_of(8191), Some(127));
        assert_eq!(kind_of(8192), None);
        assert_eq!(kind_base(16), 2816);
        assert_eq!(kind_base(48), 4352);
        assert_eq!(kind_base(80), 5888);
        assert_eq!(style_of(0), Style::Floor);
        assert_eq!(style_of(5), Style::Waterfall);
        assert_eq!(style_of(6), Style::Floor);
        assert_eq!(style_of(20), Style::Floor);
        assert_eq!(style_of(50), Style::Wall);
        assert_eq!(style_of(80), Style::Floor);
        assert_eq!(style_of(88), Style::Wall);
        assert_eq!(style_of(96), Style::Floor);
        assert_eq!(style_of(127), Style::Wall);
    }

    #[test]
    fn map_border_counts_as_same_kind() {
        // A lone cell in the corner of the map: outside counts as same,
        // the in-map neighbours are different.
        let id = id_for(16, |dx, dy| if dx < 0 || dy < 0 { None } else { Some(None) });
        // Left and top are "same" (outside), right/bottom open: BR outer corner.
        assert_eq!(id, kind_base(16) + 38);
        // Fully outside on every side: interior.
        assert_eq!(id_for(16, |_, _| None), kind_base(16));
    }

    /// Our table copies agree with what the renderer draws for every shape
    /// of every kind.
    #[test]
    fn tables_match_renderer() {
        let quads = |id: i16| {
            let data = [id, 0, 0, 0];
            let md = MapData { xsize: 1, ysize: 1, zsize: 4, data: &data };
            let mut l = Layers::default();
            build(&md, &[], 0.0, 0.0, 32.0, 32.0, 0, &mut l);
            l.ground.iter().map(|q| [q.src[0], q.src[1]]).collect::<Vec<_>>()
        };
        for kind in 0..KINDS {
            let style = style_of(kind);
            let (table, origin_shape): (&[Quarters], i16) = match style {
                Style::Floor => (&FLOOR, 47),
                Style::Wall => (&WALL, 15),
                Style::Waterfall => (&WATERFALL, 3),
            };
            // That shape's top-left quarter is the block's (0, 0).
            let origin = quads(kind_base(kind) + origin_shape)[0];
            for (shape, quarters) in table.iter().enumerate() {
                let got = quads(kind_base(kind) + shape as i16);
                assert_eq!(got.len(), 4, "kind {kind} shape {shape}");
                for (q, src) in got.iter().enumerate() {
                    let rel = [((src[0] - origin[0]) / 16.0) as u8, ((src[1] - origin[1]) / 16.0) as u8];
                    assert_eq!(rel, quarters[q], "kind {kind} shape {shape} quarter {q}");
                }
            }
        }
    }
}
