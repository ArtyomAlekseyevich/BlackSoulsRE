//! Painting tools: what each tool does to the map table, independent of
//! the UI. Every change goes through [`Painter`], which remembers the
//! original value of each touched cell (for undo) and re-shapes autotiles
//! around the changed cells when it finishes.
//!
//! Layers: the table's z = 0 and 1 are the lower layers (shown as layers 1
//! and 2), z = 2 is the upper layer (layer 3), z = 3 holds shadows (bits
//! 0..3, one per quarter) and the region id (high byte).

use crate::autotile::{self, kind_of};
use crate::rpg::Table;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pencil,
    Rect,
    Fill,
    Eraser,
    Eyedropper,
    Shadow,
    Region,
    /// Places and edits lights (`lightui.rs`).
    Lights,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Select,
        Tool::Pencil,
        Tool::Rect,
        Tool::Fill,
        Tool::Eraser,
        Tool::Eyedropper,
        Tool::Shadow,
        Tool::Region,
        Tool::Lights,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Pencil => "pencil",
            Tool::Rect => "rect",
            Tool::Fill => "fill",
            Tool::Eraser => "eraser",
            Tool::Eyedropper => "eyedropper",
            Tool::Shadow => "shadow",
            Tool::Region => "region",
            Tool::Lights => "lights",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Pencil => "Pencil",
            Tool::Rect => "Rectangle",
            Tool::Fill => "Fill",
            Tool::Eraser => "Eraser",
            Tool::Eyedropper => "Eyedropper",
            Tool::Shadow => "Shadow pen",
            Tool::Region => "Region",
            Tool::Lights => "Lights",
        }
    }

    pub fn from_name(s: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(s))
    }
}

/// Which table layer the tile tools write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerSel {
    /// Lower layer 1 (z = 0).
    L1,
    /// Lower layer 2 (z = 1).
    L2,
    /// Upper layer 3 (z = 2).
    L3,
    /// A tiles (A1-A5) go to layer 1, B-E tiles to layer 3.
    Auto,
}

impl LayerSel {
    pub const ALL: [LayerSel; 4] = [LayerSel::L1, LayerSel::L2, LayerSel::L3, LayerSel::Auto];

    pub fn label(self) -> &'static str {
        match self {
            LayerSel::L1 => "1",
            LayerSel::L2 => "2",
            LayerSel::L3 => "3",
            LayerSel::Auto => "Auto",
        }
    }

    pub fn parse(s: &str) -> Option<LayerSel> {
        match s.to_ascii_lowercase().as_str() {
            "1" => Some(LayerSel::L1),
            "2" => Some(LayerSel::L2),
            "3" => Some(LayerSel::L3),
            "auto" => Some(LayerSel::Auto),
            _ => None,
        }
    }

    /// Layer a tile id is painted on.
    pub fn z_for(self, id: i16) -> usize {
        match self {
            LayerSel::L1 => 0,
            LayerSel::L2 => 1,
            LayerSel::L3 => 2,
            LayerSel::Auto => {
                if is_a_tile(id) {
                    0
                } else {
                    2
                }
            }
        }
    }

    /// Layer the eraser and eyedropper act on at a cell: the chosen layer,
    /// or for Auto the topmost non-empty tile layer.
    pub fn z_at(self, t: &Table, x: usize, y: usize) -> usize {
        match self {
            LayerSel::L1 => 0,
            LayerSel::L2 => 1,
            LayerSel::L3 => 2,
            LayerSel::Auto => (0..3).rev().find(|&z| t.get(x, y, z) != 0).unwrap_or(0),
        }
    }
}

/// Which tile table the tile tools edit: the map's own, or one of its
/// extra layers (index into `MapDoc::extra`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    Map,
    Extra(usize),
}

/// A1-A5 tiles (ids 1536 and up) as opposed to B-E (below 1024).
pub fn is_a_tile(id: i16) -> bool {
    id >= 1536
}

/// What painting puts down: a `w` x `h` block of tile ids, row-major.
/// Autotile entries are stored as their kind's shape-0 id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brush {
    pub w: usize,
    pub h: usize,
    pub ids: Vec<i16>,
    /// Tileset the ids come from; `None` is the map's own tileset. Tiles of
    /// another tileset are painted on an extra layer of that tileset.
    pub tileset: Option<usize>,
}

impl Brush {
    pub fn single(id: i16) -> Brush {
        Brush { w: 1, h: 1, ids: vec![normalize(id)], tileset: None }
    }

    pub fn single_from(id: i16, tileset: Option<usize>) -> Brush {
        Brush { tileset, ..Brush::single(id) }
    }

    /// The id for brush cell (i, j), repeating the brush as a pattern.
    pub fn at(&self, i: usize, j: usize) -> i16 {
        let (w, h) = (self.w.max(1), self.h.max(1));
        self.ids.get((i % w) + (j % h) * w).copied().unwrap_or(0)
    }
}

impl Default for Brush {
    fn default() -> Self {
        Brush::single(0)
    }
}

/// Autotile ids collapse to their kind; others are kept.
pub fn normalize(id: i16) -> i16 {
    kind_of(id).map_or(id, autotile::kind_base)
}

/// Original values of every cell a stroke touched, by flat table index.
#[derive(Debug, Default, Clone)]
pub struct Stroke {
    pub old: BTreeMap<usize, i16>,
}

impl Stroke {
    /// (index, old, new) for each cell whose value really changed.
    pub fn changes(&self, t: &Table) -> Vec<(usize, i16, i16)> {
        self.old
            .iter()
            .filter_map(|(&i, &old)| {
                let new = t.data.get(i).copied()?;
                (new != old).then_some((i, old, new))
            })
            .collect()
    }
}

/// Applies changes to a table, recording them in a stroke.
pub struct Painter<'a> {
    pub t: &'a mut Table,
    pub stroke: &'a mut Stroke,
    /// Cells changed per tile layer (z < 3), for autotile refresh.
    touched: [BTreeSet<(usize, usize)>; 3],
}

impl<'a> Painter<'a> {
    pub fn new(t: &'a mut Table, stroke: &'a mut Stroke) -> Self {
        Painter { t, stroke, touched: Default::default() }
    }

    fn raw_set(&mut self, x: usize, y: usize, z: usize, v: i16) {
        let Some(i) = self.t.index(x, y, z) else { return };
        let old = self.t.data[i];
        self.stroke.old.entry(i).or_insert(old);
        self.t.data[i] = v;
    }

    /// Puts a tile id (autotiles as any id of their kind) at a cell.
    pub fn put(&mut self, x: usize, y: usize, z: usize, id: i16) {
        if x >= self.t.xsize || y >= self.t.ysize || z >= 3 {
            return;
        }
        self.raw_set(x, y, z, normalize(id));
        self.touched[z].insert((x, y));
    }

    /// Re-shapes every autotile in or next to a changed cell.
    pub fn finish(mut self) {
        for z in 0..3 {
            let touched = std::mem::take(&mut self.touched[z]);
            let mut cells = BTreeSet::new();
            for &(x, y) in &touched {
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                        if nx >= 0 && ny >= 0 && (nx as usize) < self.t.xsize && (ny as usize) < self.t.ysize {
                            cells.insert((nx as usize, ny as usize));
                        }
                    }
                }
            }
            for (x, y) in cells {
                self.reshape(x, y, z);
            }
        }
    }

    fn reshape(&mut self, x: usize, y: usize, z: usize) {
        let Some(kind) = kind_of(self.t.get(x, y, z)) else { return };
        let t = &*self.t;
        let want = autotile::id_for(kind, |dx, dy| {
            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
            if nx < 0 || ny < 0 || nx as usize >= t.xsize || ny as usize >= t.ysize {
                None
            } else {
                Some(kind_of(t.get(nx as usize, ny as usize, z)))
            }
        });
        if want != self.t.get(x, y, z) {
            self.raw_set(x, y, z, want);
        }
    }

    /// Paints the brush with its top-left at (x, y).
    pub fn stamp(&mut self, brush: &Brush, layer: LayerSel, x: usize, y: usize) {
        for j in 0..brush.h {
            for i in 0..brush.w {
                let id = brush.at(i, j);
                self.put(x + i, y + j, layer.z_for(id), id);
            }
        }
    }

    /// Fills the rectangle between two corners (inclusive, any order) with
    /// the brush repeated from the top-left corner.
    pub fn rect(&mut self, brush: &Brush, layer: LayerSel, a: (usize, usize), b: (usize, usize)) {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0).min(self.t.xsize.saturating_sub(1)));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1).min(self.t.ysize.saturating_sub(1)));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let id = brush.at(x - x0, y - y0);
                self.put(x, y, layer.z_for(id), id);
            }
        }
    }

    /// Flood-fills the 4-connected area around (x, y) that holds the same
    /// tile (or the same autotile kind) on the brush's layer.
    pub fn flood(&mut self, brush: &Brush, layer: LayerSel, x: usize, y: usize) {
        if x >= self.t.xsize || y >= self.t.ysize {
            return;
        }
        let z = layer.z_for(brush.at(0, 0));
        let area = flood_area(self.t, x, y, z);
        for (cx, cy) in area {
            let i = (cx as isize - x as isize).rem_euclid(brush.w.max(1) as isize) as usize;
            let j = (cy as isize - y as isize).rem_euclid(brush.h.max(1) as isize) as usize;
            self.put(cx, cy, z, brush.at(i, j));
        }
    }

    /// Clears the tile at (x, y) on the chosen layer (Auto: the topmost).
    pub fn erase(&mut self, layer: LayerSel, x: usize, y: usize) {
        if x >= self.t.xsize || y >= self.t.ysize {
            return;
        }
        let z = layer.z_at(self.t, x, y);
        self.put(x, y, z, 0);
    }

    /// Sets or clears one shadow quarter (0 TL, 1 TR, 2 BL, 3 BR).
    pub fn shadow(&mut self, x: usize, y: usize, quarter: usize, on: bool) {
        let v = self.t.get(x, y, 3) as u16;
        let bit = 1u16 << (quarter & 3);
        let nv = if on { v | bit } else { v & !bit };
        if nv != v {
            self.raw_set(x, y, 3, nv as i16);
        }
    }

    /// Sets the region id (0..63) of a cell, keeping its shadow bits.
    pub fn region(&mut self, x: usize, y: usize, region: u8) {
        let v = self.t.get(x, y, 3) as u16;
        let nv = (v & 0x00ff) | ((region.min(63) as u16) << 8);
        if nv != v && x < self.t.xsize && y < self.t.ysize {
            self.raw_set(x, y, 3, nv as i16);
        }
    }
}

/// The tile the eyedropper picks at (x, y), as a brush id.
pub fn pick(t: &Table, layer: LayerSel, x: usize, y: usize) -> i16 {
    normalize(t.get(x, y, layer.z_at(t, x, y)))
}

/// What counts as "the same" for flood fill: the id, or the autotile kind.
fn fill_class(id: i16) -> i32 {
    kind_of(id).map_or(id as i32, |k| 100_000 + k as i32)
}

/// Cells 4-connected to (x, y) holding the same tile class on layer z.
pub fn flood_area(t: &Table, x: usize, y: usize, z: usize) -> Vec<(usize, usize)> {
    if x >= t.xsize || y >= t.ysize {
        return Vec::new();
    }
    let class = fill_class(t.get(x, y, z));
    let mut seen = vec![false; t.xsize * t.ysize];
    let mut out = Vec::new();
    let mut queue = VecDeque::from([(x, y)]);
    seen[x + y * t.xsize] = true;
    while let Some((cx, cy)) = queue.pop_front() {
        out.push((cx, cy));
        let mut visit = |nx: usize, ny: usize| {
            if nx < t.xsize && ny < t.ysize && !seen[nx + ny * t.xsize] && fill_class(t.get(nx, ny, z)) == class {
                seen[nx + ny * t.xsize] = true;
                queue.push_back((nx, ny));
            }
        };
        if cx > 0 {
            visit(cx - 1, cy);
        }
        visit(cx + 1, cy);
        if cy > 0 {
            visit(cx, cy - 1);
        }
        visit(cx, cy + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autotile::kind_base;

    pub fn table(w: usize, h: usize) -> Table {
        Table { xsize: w, ysize: h, zsize: 4, data: vec![0; w * h * 4] }
    }

    const GRASS: u16 = 16; // A2 kind 0, floor

    fn shape(t: &Table, x: usize, y: usize) -> i16 {
        t.get(x, y, 0) - kind_base(GRASS)
    }

    #[test]
    fn rect_of_autotile_gets_borders() {
        let mut t = table(8, 8);
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.rect(&Brush::single(kind_base(GRASS)), LayerSel::Auto, (2, 2), (5, 4));
        p.finish();
        assert_eq!(shape(&t, 2, 2), 34, "top-left outer corner");
        assert_eq!(shape(&t, 3, 2), 20, "top edge");
        assert_eq!(shape(&t, 5, 2), 36, "top-right outer corner");
        assert_eq!(shape(&t, 2, 3), 16, "left edge");
        assert_eq!(shape(&t, 3, 3), 0, "interior");
        assert_eq!(shape(&t, 5, 3), 24, "right edge");
        assert_eq!(shape(&t, 2, 4), 40, "bottom-left outer corner");
        assert_eq!(shape(&t, 4, 4), 28, "bottom edge");
        assert_eq!(shape(&t, 5, 4), 38, "bottom-right outer corner");
        assert_eq!(t.get(1, 1, 0), 0);
        assert_eq!(s.changes(&t).len(), 12);
    }

    #[test]
    fn painting_updates_neighbours() {
        let mut t = table(8, 8);
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.rect(&Brush::single(kind_base(GRASS)), LayerSel::Auto, (2, 2), (4, 4));
        p.finish();
        assert_eq!(shape(&t, 3, 3), 0);
        // Remove the centre: the eight around it gain inner edges.
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.erase(LayerSel::L1, 3, 3);
        p.finish();
        assert_eq!(t.get(3, 3, 0), 0);
        assert_eq!(shape(&t, 3, 2), 33, "top row middle: open above and below");
        assert_eq!(shape(&t, 2, 2), 35, "corner gains an inner corner toward the hole");
        assert_eq!(shape(&t, 2, 3), 32, "left middle: open both sides");
        // Undo data covers the centre and all eight cells around it.
        assert_eq!(s.changes(&t).len(), 9);
        // A single tile added to the right of the ring joins it.
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.stamp(&Brush::single(kind_base(GRASS) + 13), LayerSel::Auto, 5, 3);
        p.finish();
        assert_eq!(shape(&t, 5, 3), 45, "joined on the left only");
        assert_eq!(shape(&t, 4, 3), 19, "ring cell: open left, inner corners on the right");
    }

    #[test]
    fn inner_corner_after_diagonal_removed() {
        let mut t = table(5, 5);
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.rect(&Brush::single(kind_base(GRASS)), LayerSel::L1, (0, 0), (4, 4));
        p.finish();
        // Whole map filled: border cells count outside as same kind.
        assert!((0..5).all(|y| (0..5).all(|x| shape(&t, x, y) == 0)));
        let mut p = Painter::new(&mut t, &mut s);
        p.erase(LayerSel::L1, 0, 0);
        p.finish();
        assert_eq!(shape(&t, 1, 1), 1, "inner corner toward the removed TL");
        assert_eq!(shape(&t, 1, 0), 16, "open to the left");
    }

    #[test]
    fn flood_fill_stays_in_bounds_and_region() {
        let mut t = table(6, 4);
        // A wall of B tiles splits the layer into left and right parts.
        for y in 0..4 {
            t.set(3, y, 0, 5);
        }
        let area = flood_area(&t, 0, 0, 0);
        assert_eq!(area.len(), 12);
        assert!(area.iter().all(|&(x, y)| x < 3 && y < 4));
        assert_eq!(flood_area(&t, 3, 2, 0).len(), 4);
        assert!(flood_area(&t, 6, 0, 0).is_empty());
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.flood(&Brush::single(1536), LayerSel::Auto, 5, 3);
        p.finish();
        assert_eq!((4..6).flat_map(|x| (0..4).map(move |y| (x, y))).filter(|&(x, y)| t.get(x, y, 0) == 1536).count(), 8);
        assert_eq!(t.get(0, 0, 0), 0);
        // Autotile shapes of one kind count as the same area.
        let mut t = table(4, 1);
        t.set(0, 0, 0, kind_base(GRASS) + 3);
        t.set(1, 0, 0, kind_base(GRASS) + 40);
        t.set(2, 0, 0, kind_base(GRASS + 1));
        assert_eq!(flood_area(&t, 0, 0, 0).len(), 2);
    }

    #[test]
    fn stamp_layers_and_pick() {
        let mut t = table(4, 4);
        let mut s = Stroke::default();
        let brush = Brush { w: 2, h: 1, ids: vec![10, 1540], tileset: None };
        let mut p = Painter::new(&mut t, &mut s);
        p.stamp(&brush, LayerSel::Auto, 3, 0); // second cell falls off the map
        p.stamp(&brush, LayerSel::Auto, 0, 1);
        p.finish();
        assert_eq!(t.get(3, 0, 2), 10);
        assert_eq!(t.get(0, 1, 2), 10);
        assert_eq!(t.get(1, 1, 0), 1540);
        assert_eq!(pick(&t, LayerSel::Auto, 0, 1), 10);
        assert_eq!(pick(&t, LayerSel::L1, 1, 1), 1540);
        t.set(2, 2, 0, kind_base(GRASS) + 17);
        assert_eq!(pick(&t, LayerSel::Auto, 2, 2), kind_base(GRASS));
    }

    #[test]
    fn shadow_and_region_bits() {
        let mut t = table(2, 2);
        let mut s = Stroke::default();
        let mut p = Painter::new(&mut t, &mut s);
        p.shadow(1, 1, 0, true);
        p.shadow(1, 1, 3, true);
        p.region(1, 1, 42);
        p.shadow(1, 1, 0, false);
        p.region(5, 5, 1);
        assert_eq!(t.get(1, 1, 3), (42 << 8) | 0b1000);
        assert_eq!(s.old.len(), 1);
    }

    #[test]
    fn names() {
        for tool in Tool::ALL {
            assert_eq!(Tool::from_name(tool.name()), Some(tool));
        }
        assert_eq!(LayerSel::parse("AUTO"), Some(LayerSel::Auto));
        assert_eq!(LayerSel::Auto.z_for(5), 2);
        assert_eq!(LayerSel::Auto.z_for(2816), 0);
        assert_eq!(LayerSel::L2.z_for(5), 1);
    }
}
