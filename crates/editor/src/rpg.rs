//! Views of the RPG Maker VX Ace data the editor shows: map tree, maps with
//! their events, tilesets, and the `Table` binary blob (read and written).
//!
//! Everything here is defensive: unexpected shapes become defaults or
//! warnings pushed to a caller-supplied list, never panics.

use rgx_formats::marshal::Value;
use std::sync::RwLock;

/// What a new game starts with, as far as the editor's previews care.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewGame {
    /// Actor ids of the starting party.
    pub party: Vec<i64>,
    /// The character sheet and index the party's leader walks around as.
    pub leader: Option<(String, i32)>,
}

static NEW_GAME: RwLock<NewGame> = RwLock::new(NewGame { party: Vec::new(), leader: None });

/// Sets what a new game starts with; events read after this know which of
/// their pages a new game shows.
pub fn set_new_game(g: NewGame) {
    *NEW_GAME.write().unwrap_or_else(|e| e.into_inner()) = g;
}

pub fn new_game() -> NewGame {
    NEW_GAME.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A decoded RGSS `Table`: up to three dimensions of i16.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub xsize: usize,
    pub ysize: usize,
    pub zsize: usize,
    pub data: Vec<i16>,
}

impl Table {
    pub fn get(&self, x: usize, y: usize, z: usize) -> i16 {
        if x >= self.xsize || y >= self.ysize || z >= self.zsize {
            return 0;
        }
        self.data.get(x + self.xsize * (y + self.ysize * z)).copied().unwrap_or(0)
    }

    /// Flat index of (x, y, z), or `None` outside the table.
    pub fn index(&self, x: usize, y: usize, z: usize) -> Option<usize> {
        (x < self.xsize && y < self.ysize && z < self.zsize).then(|| x + self.xsize * (y + self.ysize * z))
    }

    /// Writes a value; out of range writes are ignored.
    #[cfg(test)]
    pub fn set(&mut self, x: usize, y: usize, z: usize, v: i16) {
        if let Some(i) = self.index(x, y, z) {
            if let Some(slot) = self.data.get_mut(i) {
                *slot = v;
            }
        }
    }

    /// Encodes the table in the `Table#_dump` layout `parse_table` reads.
    /// `dims` is the dimension count stored in the header.
    pub fn to_bytes(&self, dims: i32) -> Vec<u8> {
        let mut b = Vec::with_capacity(20 + self.data.len() * 2);
        for v in [dims, self.xsize as i32, self.ysize as i32, self.zsize as i32, self.data.len() as i32] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in &self.data {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }
}

fn le_i32(b: &[u8], at: usize) -> Option<i32> {
    let s = b.get(at..at + 4)?;
    Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Decodes a `Table` dump: five little-endian i32 (dimensions, xsize, ysize,
/// zsize, element count) followed by that many little-endian i16.
pub fn parse_table(bytes: &[u8]) -> Result<Table, String> {
    let mut head = [0i32; 5];
    for (i, h) in head.iter_mut().enumerate() {
        *h = le_i32(bytes, i * 4).ok_or("Table header is truncated")?;
    }
    let [_dims, xs, ys, zs, count] = head;
    if xs < 0 || ys < 0 || zs < 0 || count < 0 {
        return Err(format!("Table has negative size {xs}x{ys}x{zs} ({count})"));
    }
    let (xs, ys, zs, count) = (xs as usize, ys as usize, zs as usize, count as usize);
    let product = xs.checked_mul(ys).and_then(|v| v.checked_mul(zs)).ok_or("Table size overflows")?;
    if product != count {
        return Err(format!("Table {xs}x{ys}x{zs} claims {count} elements"));
    }
    let body = &bytes[20..];
    if body.len() / 2 < count {
        return Err(format!("Table needs {count} elements, has {}", body.len() / 2));
    }
    let data = body.as_chunks::<2>().0.iter().take(count).map(|c| i16::from_le_bytes(*c)).collect();
    Ok(Table { xsize: xs, ysize: ys, zsize: zs, data })
}

pub fn table_of(v: Option<&Value>) -> Result<Table, String> {
    match v {
        Some(Value::UserData { class, data }) if class == "Table" => parse_table(data),
        Some(Value::UserData { class, .. }) => Err(format!("expected Table, found {class}")),
        Some(Value::Nil) | None => Err("missing Table".into()),
        Some(_) => Err("expected Table, found another value".into()),
    }
}

/// Lossy UTF-8 text of a string value; anything else is empty.
pub fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_bytes).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

pub fn int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Int(i)) => *i,
        Some(Value::Float(f)) if f.is_finite() => *f as i64,
        _ => 0,
    }
}

pub fn boolean(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}

// ---------------------------------------------------------------------------
// Map tree

#[derive(Debug, Clone, PartialEq)]
pub struct MapInfo {
    pub id: u32,
    pub name: String,
    pub parent_id: u32,
    pub order: i64,
}

/// Reads `MapInfos.rvdata2`: a Hash of id -> `RPG::MapInfo`.
pub fn parse_map_infos(v: &Value, warn: &mut Vec<String>) -> Result<Vec<MapInfo>, String> {
    let Value::Hash(pairs) = v else {
        return Err("MapInfos is not a Hash".into());
    };
    let mut out = Vec::new();
    for (k, info) in pairs {
        let Some(id) = k.as_int().and_then(|i| u32::try_from(i).ok()) else {
            warn.push("MapInfos: skipped an entry with a non-integer key".into());
            continue;
        };
        if !matches!(info, Value::Object { .. }) {
            warn.push(format!("MapInfos: entry {id} is not an object, skipped"));
            continue;
        }
        out.push(MapInfo {
            id,
            name: text(info.ivar("@name")),
            parent_id: u32::try_from(int(info.ivar("@parent_id"))).unwrap_or(0),
            order: int(info.ivar("@order")),
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    /// Index into the `MapInfo` slice the tree was built from.
    pub index: usize,
    pub depth: usize,
    pub has_children: bool,
}

/// Flattens the map hierarchy in display order: each node is followed by its
/// children, siblings sorted by `order` then id. Maps whose parent is missing
/// (or that sit in a parent cycle) are shown at the top level.
pub fn map_tree(infos: &[MapInfo]) -> Vec<TreeRow> {
    use std::collections::{HashMap, HashSet};
    let by_id: HashMap<u32, usize> = infos.iter().enumerate().map(|(i, m)| (m.id, i)).collect();
    // A node is a root if its parent chain does not reach a real root without looping.
    let reaches_root = |start: usize| -> bool {
        let mut seen = HashSet::new();
        let mut cur = start;
        loop {
            if !seen.insert(cur) {
                return false;
            }
            let p = infos[cur].parent_id;
            match by_id.get(&p) {
                Some(&pi) if p != infos[cur].id => cur = pi,
                Some(_) => return false,
                None => return true,
            }
        }
    };
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, m) in infos.iter().enumerate() {
        let parent = match by_id.get(&m.parent_id) {
            Some(&pi) if pi != i && reaches_root(i) => Some(pi),
            _ => None,
        };
        children.entry(parent).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&i| (infos[i].order, infos[i].id));
    }
    let mut out = Vec::with_capacity(infos.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();
    if let Some(roots) = children.get(&None) {
        stack.extend(roots.iter().rev().map(|&i| (i, 0)));
    }
    let mut emitted = vec![false; infos.len()];
    while let Some((i, depth)) = stack.pop() {
        if std::mem::replace(&mut emitted[i], true) {
            continue;
        }
        let kids = children.get(&Some(i));
        out.push(TreeRow { index: i, depth, has_children: kids.is_some_and(|k| !k.is_empty()) });
        if let Some(kids) = kids {
            stack.extend(kids.iter().rev().map(|&k| (k, depth + 1)));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Maps and events

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Graphic {
    pub tile_id: i32,
    pub character_name: String,
    pub character_index: i32,
    pub direction: i32,
    pub pattern: i32,
}

impl Graphic {
    pub fn is_empty(&self) -> bool {
        self.tile_id <= 0 && self.character_name.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub graphic: Graphic,
    pub trigger: i64,
    pub priority_type: i64,
    pub through: bool,
    pub direction_fix: bool,
    pub walk_anime: bool,
    pub step_anime: bool,
    pub move_speed: i64,
    pub move_frequency: i64,
    pub command_count: usize,
    /// The page has a condition a new game does not meet: a switch, a
    /// self switch, a variable above zero, an item, or an actor who is not
    /// in the starting party.
    pub locked: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Event {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub pages: Vec<Page>,
}

impl Event {
    /// Which page a new game shows, as the game picks it: the last one
    /// whose conditions are met with every switch off, every variable 0,
    /// no items and the starting party. `None`: the event is not there yet.
    pub fn start_index(&self) -> Option<usize> {
        self.pages.iter().rposition(|p| !p.locked)
    }

    pub fn start_page(&self) -> Option<&Page> {
        self.start_index().map(|i| &self.pages[i])
    }
}

#[derive(Debug, Clone, Default)]
pub struct Map {
    pub width: usize,
    pub height: usize,
    pub tileset_id: usize,
    pub display_name: String,
    /// File name of the image drawn behind the tiles (`Graphics/Parallaxes`), or empty.
    pub parallax_name: String,
    pub data: Table,
    /// Sorted by id.
    pub events: Vec<Event>,
}

pub fn trigger_word(t: i64) -> &'static str {
    match t {
        0 => "Action Button",
        1 => "Player Touch",
        2 => "Event Touch",
        3 => "Autorun",
        4 => "Parallel",
        _ => "Unknown",
    }
}

pub fn priority_word(p: i64) -> &'static str {
    match p {
        0 => "Below characters",
        1 => "Same as characters",
        2 => "Above characters",
        _ => "Unknown",
    }
}

fn parse_page(v: &Value) -> Page {
    let g = v.ivar("@graphic");
    let gi = |name: &str| int(g.and_then(|g| g.ivar(name))).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    Page {
        graphic: Graphic {
            tile_id: gi("@tile_id"),
            character_name: text(g.and_then(|g| g.ivar("@character_name"))),
            character_index: gi("@character_index"),
            direction: gi("@direction"),
            pattern: gi("@pattern"),
        },
        trigger: int(v.ivar("@trigger")),
        priority_type: int(v.ivar("@priority_type")),
        through: boolean(v.ivar("@through")),
        direction_fix: boolean(v.ivar("@direction_fix")),
        walk_anime: boolean(v.ivar("@walk_anime")),
        step_anime: boolean(v.ivar("@step_anime")),
        move_speed: int(v.ivar("@move_speed")),
        move_frequency: int(v.ivar("@move_frequency")),
        command_count: v.ivar("@list").and_then(Value::as_array).map_or(0, <[Value]>::len),
        locked: v.ivar("@condition").is_some_and(|c| {
            let on = |name: &str| boolean(c.ivar(name));
            on("@switch1_valid")
                || on("@switch2_valid")
                || on("@self_switch_valid")
                || on("@item_valid")
                || (on("@variable_valid") && int(c.ivar("@variable_value")) > 0)
                || (on("@actor_valid") && !new_game().party.contains(&int(c.ivar("@actor_id"))))
        }),
    }
}

pub fn parse_event(key: Option<i64>, v: &Value) -> Option<Event> {
    if !matches!(v, Value::Object { .. }) {
        return None;
    }
    let id = v.ivar("@id").and_then(Value::as_int).or(key)?;
    let to_i32 = |n: i64| n.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    Some(Event {
        id: u32::try_from(id).ok()?,
        name: text(v.ivar("@name")),
        x: to_i32(int(v.ivar("@x"))),
        y: to_i32(int(v.ivar("@y"))),
        pages: v.ivar("@pages").and_then(Value::as_array).unwrap_or(&[]).iter().map(parse_page).collect(),
    })
}

/// Reads an `RPG::Map`. The tile table must be present; everything else
/// falls back to defaults with a warning.
pub fn parse_map(v: &Value, warn: &mut Vec<String>) -> Result<Map, String> {
    if !matches!(v, Value::Object { .. }) {
        return Err("map file does not hold an object".into());
    }
    let mut data = table_of(v.ivar("@data")).map_err(|e| format!("map @data: {e}"))?;
    let width = usize::try_from(int(v.ivar("@width"))).unwrap_or(0);
    let height = usize::try_from(int(v.ivar("@height"))).unwrap_or(0);
    if (width, height) != (data.xsize, data.ysize) {
        warn.push(format!(
            "map says {width}x{height} but its table is {}x{}; using the table",
            data.xsize, data.ysize
        ));
    }
    if data.zsize < 4 {
        warn.push(format!("map table has {} layers, expected 4", data.zsize));
        // Pad to four layers so later code can assume them.
        let (w, h) = (data.xsize, data.ysize);
        data.data.resize(w * h * 4, 0);
        data.zsize = 4;
    }
    let mut events = Vec::new();
    match v.ivar("@events") {
        Some(Value::Hash(pairs)) => {
            for (k, e) in pairs {
                match parse_event(k.as_int(), e) {
                    Some(ev) => events.push(ev),
                    None => warn.push("skipped an unreadable event".into()),
                }
            }
        }
        Some(Value::Nil) | None => {}
        Some(_) => warn.push("map @events is not a Hash".into()),
    }
    events.sort_by_key(|e| e.id);
    Ok(Map {
        width: data.xsize,
        height: data.ysize,
        tileset_id: usize::try_from(int(v.ivar("@tileset_id"))).unwrap_or(0),
        display_name: text(v.ivar("@display_name")),
        parallax_name: text(v.ivar("@parallax_name")),
        data,
        events,
    })
}

// ---------------------------------------------------------------------------
// Tilesets

#[derive(Debug, Clone, Default)]
pub struct Tileset {
    pub name: String,
    pub sheet_names: [String; 9],
    pub flags: Vec<i16>,
}

pub const SHEET_LABELS: [&str; 9] = ["A1", "A2", "A3", "A4", "A5", "B", "C", "D", "E"];

/// Reads `Tilesets.rvdata2`, an Array indexed by tileset id.
pub fn parse_tilesets(v: &Value, warn: &mut Vec<String>) -> Vec<Option<Tileset>> {
    let Some(list) = v.as_array() else {
        warn.push("Tilesets is not an Array".into());
        return Vec::new();
    };
    list.iter()
        .enumerate()
        .map(|(i, t)| {
            if !matches!(t, Value::Object { .. }) {
                return None;
            }
            let mut sheet_names: [String; 9] = Default::default();
            if let Some(names) = t.ivar("@tileset_names").and_then(Value::as_array) {
                for (slot, n) in sheet_names.iter_mut().zip(names) {
                    *slot = text(Some(n));
                }
            }
            let flags = match table_of(t.ivar("@flags")) {
                Ok(tab) => tab.data,
                Err(e) => {
                    warn.push(format!("tileset {i} flags: {e}"));
                    Vec::new()
                }
            };
            Some(Tileset { name: text(t.ivar("@name")), sheet_names, flags })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Character sheets

/// Where one character frame sits on its sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharCell {
    /// Source rectangle x, y, w, h in texels.
    pub src: [f32; 4],
    /// Objects (`!` names) sit on the tile; others are raised by 4 px.
    pub object: bool,
}

/// A `$` sign right at the start, or right after a leading `!`, marks a
/// sheet holding a single character.
pub fn is_single_character(name: &str) -> bool {
    let mut c = name.chars();
    match c.next() {
        Some('$') => true,
        Some('!') => c.next() == Some('$'),
        _ => false,
    }
}

pub fn character_cell(name: &str, index: i32, direction: i32, pattern: i32, sheet_w: u32, sheet_h: u32) -> Option<CharCell> {
    let single = is_single_character(name);
    let (cols, rows) = if single { (3, 4) } else { (12, 8) };
    let (cw, ch) = (sheet_w / cols, sheet_h / rows);
    if cw == 0 || ch == 0 {
        return None;
    }
    let (bx, by) = if single {
        (0, 0)
    } else {
        let i = index.clamp(0, 7) as u32;
        ((i % 4) * 3, (i / 4) * 4)
    };
    let row = match direction {
        4 => 1,
        6 => 2,
        8 => 3,
        _ => 0,
    };
    let col = pattern.clamp(0, 2) as u32;
    Some(CharCell {
        src: [((bx + col) * cw) as f32, ((by + row) * ch) as f32, cw as f32, ch as f32],
        object: name.starts_with('!'),
    })
}

/// Destination of a character frame of size `w` x `h` standing on tile
/// (tx, ty), in map pixels: feet at the bottom centre of the tile.
pub fn character_dst(tx: i32, ty: i32, w: f32, h: f32, object: bool) -> [f32; 4] {
    let lift = if object { 0.0 } else { 4.0 };
    let x = tx as f32 * 32.0 + 16.0 - w / 2.0;
    let y = ty as f32 * 32.0 + 32.0 - h - lift;
    [x, y, w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_bytes(x: i32, y: i32, z: i32, vals: &[i16]) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [3, x, y, z, vals.len() as i32] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in vals {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn table_decoding() {
        let vals: Vec<i16> = (0..2 * 3 * 4).map(|i| i as i16 * 100 - 700).collect();
        let t = parse_table(&table_bytes(2, 3, 4, &vals)).unwrap();
        assert_eq!((t.xsize, t.ysize, t.zsize), (2, 3, 4));
        assert_eq!(t.data, vals);
        // index x + xsize*(y + ysize*z)
        assert_eq!(t.get(1, 2, 3), vals[1 + 2 * (2 + 3 * 3)]);
        assert_eq!(t.get(2, 0, 0), 0, "out of range reads are zero");
        assert_eq!(parse_table(&table_bytes(1, 1, 1, &[-2])).unwrap().data, vec![-2]);
        assert_eq!(t.to_bytes(3), table_bytes(2, 3, 4, &vals));
        let mut t = t;
        t.set(1, 2, 3, 77);
        t.set(9, 9, 9, 1);
        assert_eq!(t.get(1, 2, 3), 77);
        assert_eq!(t.index(2, 0, 0), None);
    }

    #[test]
    fn table_rejects_bad_input() {
        assert!(parse_table(&[1, 2, 3]).is_err());
        let mut short = table_bytes(2, 2, 1, &[1, 2, 3, 4]);
        short.truncate(short.len() - 2);
        assert!(parse_table(&short).is_err());
        let mut lying = table_bytes(2, 2, 1, &[1, 2, 3, 4]);
        lying[16] = 9; // count no longer matches 2*2*1
        assert!(parse_table(&lying).is_err());
        assert!(parse_table(&table_bytes(-1, 2, 1, &[])).is_err());
        let mut huge = table_bytes(1, 1, 1, &[0]);
        huge[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
        huge[8..12].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(parse_table(&huge).is_err());
    }

    fn info(id: i64, parent: i64, order: i64) -> (Value, Value) {
        let obj = Value::Object {
            class: "RPG::MapInfo".into(),
            ivars: vec![
                ("@name".into(), Value::Str(format!("M{id}").into_bytes())),
                ("@parent_id".into(), Value::Int(parent)),
                ("@order".into(), Value::Int(order)),
            ],
        };
        (Value::Int(id), obj)
    }

    #[test]
    fn map_tree_ordering() {
        let v = Value::Hash(vec![
            info(5, 0, 3),
            info(1, 0, 1),
            info(2, 1, 5),
            info(3, 1, 2),
            info(4, 3, 4),
            info(9, 77, 0), // parent missing: top level
            info(7, 8, 9),  // 7 <-> 8 cycle: both top level
            info(8, 7, 10),
            (Value::Str(b"junk".to_vec()), Value::Nil),
            (Value::Int(6), Value::Int(1)),
        ]);
        let mut warn = Vec::new();
        let infos = parse_map_infos(&v, &mut warn).unwrap();
        assert_eq!(warn.len(), 2);
        assert_eq!(infos.iter().find(|m| m.id == 2).unwrap().name, "M2");
        let rows = map_tree(&infos);
        let got: Vec<(u32, usize)> = rows.iter().map(|r| (infos[r.index].id, r.depth)).collect();
        assert_eq!(got, vec![(9, 0), (1, 0), (3, 1), (4, 2), (2, 1), (5, 0), (7, 0), (8, 0)]);
        let kids: Vec<bool> = rows.iter().map(|r| r.has_children).collect();
        assert_eq!(kids, vec![false, true, true, false, false, false, false, false]);
        assert!(parse_map_infos(&Value::Nil, &mut warn).is_err());
    }

    #[test]
    fn character_cells() {
        // Normal sheet 384x256: 12x8 cells of 32x32.
        let c = character_cell("People1", 5, 6, 2, 384, 256).unwrap();
        // index 5 -> block (1, 1) => cells x 3.., y 4..; right = row 2; pattern 2.
        assert_eq!(c.src, [(3 + 2) as f32 * 32.0, (4 + 2) as f32 * 32.0, 32.0, 32.0]);
        assert!(!c.object);
        let c = character_cell("People1", 0, 2, 0, 384, 256).unwrap();
        assert_eq!(c.src, [0.0, 0.0, 32.0, 32.0]);
        let c = character_cell("People1", 3, 8, 1, 384, 256).unwrap();
        assert_eq!(c.src, [(9 + 1) as f32 * 32.0, 3.0 * 32.0, 32.0, 32.0]);
        // `$` single: 3x4 cells over the whole sheet, index ignored.
        let c = character_cell("$Big", 6, 4, 1, 144, 256).unwrap();
        assert_eq!(c.src, [48.0, 64.0, 48.0, 64.0]);
        assert!(!c.object);
        // `!$` single object.
        let c = character_cell("!$Door", 0, 8, 0, 96, 128).unwrap();
        assert_eq!(c.src, [0.0, 96.0, 32.0, 32.0]);
        assert!(c.object);
        // `!` alone: normal layout, object.
        let c = character_cell("!Chest", 1, 2, 0, 384, 256).unwrap();
        assert_eq!(c.src[0], 96.0);
        assert!(c.object);
        assert!(!is_single_character("A$b"));
        // Degenerate sheets and out-of-range values do not panic.
        assert!(character_cell("x", 0, 2, 0, 5, 5).is_none());
        let c = character_cell("x", 99, 3, 9, 384, 256).unwrap();
        assert_eq!(c.src, [(9 + 2) as f32 * 32.0, 4.0 * 32.0, 32.0, 32.0]);
        // Placement: feet at tile bottom centre, raised 4 px unless object.
        assert_eq!(character_dst(2, 3, 32.0, 48.0, false), [64.0, 96.0 + 32.0 - 48.0 - 4.0, 32.0, 48.0]);
        assert_eq!(character_dst(0, 0, 48.0, 64.0, true), [-8.0, -32.0, 48.0, 64.0]);
    }

    #[test]
    fn map_parsing_is_lenient() {
        let page = Value::Object {
            class: "RPG::Event::Page".into(),
            ivars: vec![
                ("@trigger".into(), Value::Int(3)),
                ("@list".into(), Value::Array(vec![Value::Nil, Value::Nil])),
                (
                    "@graphic".into(),
                    Value::Object {
                        class: "RPG::Event::Page::Graphic".into(),
                        ivars: vec![("@character_name".into(), Value::Str(b"$Hero".to_vec()))],
                    },
                ),
            ],
        };
        let ev = Value::Object {
            class: "RPG::Event".into(),
            ivars: vec![
                ("@id".into(), Value::Int(4)),
                ("@x".into(), Value::Int(1)),
                ("@y".into(), Value::Int(2)),
                ("@pages".into(), Value::Array(vec![page])),
            ],
        };
        let map = Value::Object {
            class: "RPG::Map".into(),
            ivars: vec![
                ("@width".into(), Value::Int(2)),
                ("@height".into(), Value::Int(2)),
                ("@data".into(), Value::UserData { class: "Table".into(), data: table_bytes(2, 2, 4, &[1; 16]) }),
                ("@events".into(), Value::Hash(vec![(Value::Int(4), ev), (Value::Int(5), Value::Nil)])),
            ],
        };
        let mut warn = Vec::new();
        let m = parse_map(&map, &mut warn).unwrap();
        assert_eq!(warn.len(), 1);
        assert_eq!(m.events.len(), 1);
        let p = &m.events[0].pages[0];
        assert_eq!((p.trigger, p.command_count, p.graphic.character_name.as_str()), (3, 2, "$Hero"));
        assert!(parse_map(&Value::Nil, &mut warn).is_err());
    }

    #[test]
    fn a_new_game_shows_the_last_page_whose_conditions_it_meets() {
        let page = |conditions: &[(&str, Value)]| Value::Object {
            class: "RPG::Event::Page".into(),
            ivars: vec![(
                "@condition".into(),
                Value::Object {
                    class: "RPG::Event::Page::Condition".into(),
                    ivars: conditions.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
                },
            )],
        };
        let event = |pages: Vec<Value>| {
            let v = Value::Object { class: "RPG::Event".into(), ivars: vec![("@id".into(), Value::Int(1)), ("@pages".into(), Value::Array(pages))] };
            parse_event(None, &v).unwrap()
        };
        let switch = page(&[("@switch1_valid", Value::Bool(true))]);
        let own = page(&[("@self_switch_valid", Value::Bool(true))]);
        let item = page(&[("@item_valid", Value::Bool(true))]);
        // A variable is 0 in a new game: at least 0 is met, at least 1 is not.
        let zero = page(&[("@variable_valid", Value::Bool(true)), ("@variable_value", Value::Int(0))]);
        let one = page(&[("@variable_valid", Value::Bool(true)), ("@variable_value", Value::Int(1))]);
        // No such actor in the starting party.
        let actor = page(&[("@actor_valid", Value::Bool(true)), ("@actor_id", Value::Int(987_654))]);
        let free = page(&[]);
        assert_eq!(event(vec![free.clone(), switch.clone()]).start_index(), Some(0));
        assert_eq!(event(vec![free.clone(), zero.clone(), one, own.clone()]).start_index(), Some(1));
        assert_eq!(event(vec![free.clone(), free.clone(), item, actor]).start_index(), Some(1));
        let hidden = event(vec![switch, own]);
        assert_eq!(hidden.start_index(), None);
        assert!(hidden.start_page().is_none());
    }
}
