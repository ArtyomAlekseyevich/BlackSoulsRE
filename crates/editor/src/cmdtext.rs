//! Human-readable event command lines, in the style of RPG Maker's event
//! editor: "Control Switches: [0012: name] = ON", "Wait: 60 frames", ...
//!
//! Names of switches, variables and database objects come from [`Db`],
//! loaded from the game's data files. With a translation table, names and
//! message text are shown translated; the stored data is never changed.

use crate::cmdedit;
use crate::translate::Table;
use rgx_formats::marshal::Value;
use std::collections::HashMap;

/// Kinds of named things a command can refer to by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Switch,
    Variable,
    CommonEvent,
    Map,
    Actor,
    Class,
    Skill,
    Item,
    Weapon,
    Armor,
    Enemy,
    Troop,
    State,
    Animation,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Switch => "Switch",
            Kind::Variable => "Variable",
            Kind::CommonEvent => "Common Event",
            Kind::Map => "Map",
            Kind::Actor => "Actor",
            Kind::Class => "Class",
            Kind::Skill => "Skill",
            Kind::Item => "Item",
            Kind::Weapon => "Weapon",
            Kind::Armor => "Armor",
            Kind::Enemy => "Enemy",
            Kind::Troop => "Troop",
            Kind::State => "State",
            Kind::Animation => "Animation",
        }
    }

    /// Data file holding the objects (System for switches and variables).
    fn file(self) -> &'static str {
        match self {
            Kind::Switch | Kind::Variable => "Data/System.rvdata2",
            Kind::CommonEvent => "Data/CommonEvents.rvdata2",
            Kind::Map => "Data/MapInfos.rvdata2",
            Kind::Actor => "Data/Actors.rvdata2",
            Kind::Class => "Data/Classes.rvdata2",
            Kind::Skill => "Data/Skills.rvdata2",
            Kind::Item => "Data/Items.rvdata2",
            Kind::Weapon => "Data/Weapons.rvdata2",
            Kind::Armor => "Data/Armors.rvdata2",
            Kind::Enemy => "Data/Enemies.rvdata2",
            Kind::Troop => "Data/Troops.rvdata2",
            Kind::State => "Data/States.rvdata2",
            Kind::Animation => "Data/Animations.rvdata2",
        }
    }

    const LOADED: [Kind; 12] = [
        Kind::Switch,
        Kind::Variable,
        Kind::CommonEvent,
        Kind::Actor,
        Kind::Class,
        Kind::Skill,
        Kind::Item,
        Kind::Weapon,
        Kind::Armor,
        Kind::Enemy,
        Kind::Troop,
        Kind::State,
    ];
}

/// Names by id for each kind.
#[derive(Default, Debug, Clone)]
pub struct Db {
    names: HashMap<Kind, Vec<(i64, String)>>,
}

fn lossy(v: Option<&Value>) -> String {
    v.and_then(Value::as_bytes).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

impl Db {
    /// Loads every kind through `read` (a data file path to its decoded
    /// value). `maps` gives map ids and names (from MapInfos). Files that
    /// are missing just leave their kind empty.
    pub fn load(read: &mut dyn FnMut(&str) -> Option<Value>, maps: &[(u32, String)]) -> Db {
        let mut db = Db::default();
        let mut cache: HashMap<&str, Option<Value>> = HashMap::new();
        for kind in Kind::LOADED {
            let v = cache.entry(kind.file()).or_insert_with(|| read(kind.file()));
            let Some(v) = v else { continue };
            let list: Vec<(i64, String)> = match kind {
                Kind::Switch | Kind::Variable => {
                    let field = if kind == Kind::Switch { "@switches" } else { "@variables" };
                    let items = v.ivar(field).and_then(Value::as_array).unwrap_or(&[]);
                    items.iter().enumerate().skip(1).map(|(i, n)| (i as i64, lossy(Some(n)))).collect()
                }
                _ => {
                    let items = v.as_array().unwrap_or(&[]);
                    items
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| matches!(o, Value::Object { .. }))
                        .map(|(i, o)| (o.ivar("@id").and_then(Value::as_int).unwrap_or(i as i64), lossy(o.ivar("@name"))))
                        .collect()
                }
            };
            db.names.insert(kind, list);
        }
        let mut maps: Vec<(i64, String)> = maps.iter().map(|(id, n)| (*id as i64, n.clone())).collect();
        maps.sort_by_key(|(id, _)| *id);
        db.names.insert(Kind::Map, maps);
        db
    }

    #[cfg(test)]
    pub fn set(&mut self, kind: Kind, list: Vec<(i64, String)>) {
        self.names.insert(kind, list);
    }

    /// Every (id, original name) of a kind, in id order.
    pub fn list(&self, kind: Kind) -> &[(i64, String)] {
        self.names.get(&kind).map_or(&[], Vec::as_slice)
    }

    pub fn name(&self, kind: Kind, id: i64) -> Option<&str> {
        let list = self.names.get(&kind)?;
        // Lists are id-ordered and usually dense, so try the direct slot first.
        let direct = usize::try_from(id - 1).ok().and_then(|i| list.get(i)).filter(|(k, _)| *k == id);
        direct.or_else(|| list.iter().find(|(k, _)| *k == id)).map(|(_, n)| n.as_str())
    }
}

/// What a description needs: the names, and translations when shown.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub db: &'a Db,
    /// None shows the original text.
    pub tr: Option<&'a Table>,
}

impl<'a> Ctx<'a> {
    /// The same context without translations (for "original" hovers).
    pub fn raw(&self) -> Ctx<'a> {
        Ctx { db: self.db, tr: None }
    }

    /// Text as shown: translated when there is a translation.
    pub fn text(&self, s: &str) -> String {
        match self.tr.and_then(|t| t.get(s)) {
            Some(t) => t.to_string(),
            None => s.to_string(),
        }
    }

    /// The shown name of a database object, or "" when unknown.
    pub fn name(&self, kind: Kind, id: i64) -> String {
        self.db.name(kind, id).map(|n| self.text(n)).unwrap_or_default()
    }

    /// "[0012: name]" for switches and variables.
    pub fn slot(&self, kind: Kind, id: i64) -> String {
        let n = self.name(kind, id);
        if n.is_empty() {
            format!("[{id:04}]")
        } else {
            format!("[{id:04}: {n}]")
        }
    }

    /// A switch or variable range: one slot, or "[0001..0004]".
    pub fn range(&self, kind: Kind, a: i64, b: i64) -> String {
        if a == b {
            self.slot(kind, a)
        } else {
            format!("[{a:04}..{b:04}]")
        }
    }

    /// "7 name" for database objects.
    pub fn obj(&self, kind: Kind, id: i64) -> String {
        let n = self.name(kind, id);
        if n.is_empty() {
            format!("{id}")
        } else {
            format!("{id} {n}")
        }
    }

    pub fn map(&self, id: i64) -> String {
        let n = self.name(Kind::Map, id);
        if n.is_empty() {
            format!("Map {id:03}")
        } else {
            format!("Map {id:03} {n}")
        }
    }
}

// ---- parameter access, tolerant of odd data

fn int(p: &[Value], i: usize) -> i64 {
    match p.get(i) {
        Some(Value::Int(v)) => *v,
        Some(Value::Bool(b)) => *b as i64,
        Some(Value::Float(f)) => *f as i64,
        _ => 0,
    }
}

fn boolean(p: &[Value], i: usize) -> bool {
    match p.get(i) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Int(v)) => *v != 0,
        _ => false,
    }
}

fn string(p: &[Value], i: usize) -> String {
    match p.get(i) {
        Some(Value::Str(b)) => String::from_utf8_lossy(b).into_owned(),
        Some(Value::Symbol(s)) => s.clone(),
        _ => String::new(),
    }
}

fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

/// Four f64s of a `Tone` or `Color`.
pub fn quad(v: Option<&Value>) -> [f64; 4] {
    let mut out = [0.0; 4];
    if let Some(Value::UserData { data, .. }) = v {
        for (k, slot) in out.iter_mut().enumerate() {
            if let Some(b) = data.get(k * 8..k * 8 + 8) {
                *slot = f64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
            }
        }
    }
    out
}

pub fn make_quad(class: &str, q: [f64; 4]) -> Value {
    Value::UserData { class: class.into(), data: q.iter().flat_map(|v| v.to_le_bytes()).collect() }
}

/// "file (80, 100)" for an `RPG::AudioFile`.
pub fn audio(v: Option<&Value>) -> String {
    let Some(v) = v else { return "(None)".into() };
    let name = lossy(v.ivar("@name"));
    let vol = v.ivar("@volume").and_then(Value::as_int).unwrap_or(100);
    let pitch = v.ivar("@pitch").and_then(Value::as_int).unwrap_or(100);
    if name.is_empty() {
        "(None)".into()
    } else {
        format!("{name} ({vol}, {pitch})")
    }
}

pub const SWITCH_OPS: [&str; 2] = ["ON", "OFF"];
pub const VAR_OPS: [&str; 6] = ["=", "+=", "-=", "*=", "/=", "%="];
pub const COMPARE: [&str; 6] = ["==", ">=", "<=", ">", "<", "!="];
pub const BACKGROUNDS: [&str; 3] = ["Normal", "Dim", "Transparent"];
pub const POSITIONS: [&str; 3] = ["Top", "Middle", "Bottom"];
pub const FADES: [&str; 3] = ["Black", "White", "None"];

pub fn direction(d: i64) -> &'static str {
    match d {
        2 => "Down",
        4 => "Left",
        6 => "Right",
        8 => "Up",
        0 => "Retain",
        _ => "?",
    }
}

pub fn character(id: i64) -> String {
    match id {
        -1 => "Player".into(),
        0 => "This Event".into(),
        n => format!("Event {n:03}"),
    }
}

pub fn button(k: i64) -> String {
    match k {
        2 => "Down".into(),
        4 => "Left".into(),
        6 => "Right".into(),
        8 => "Up".into(),
        11 => "A".into(),
        12 => "B".into(),
        13 => "C".into(),
        14 => "X".into(),
        15 => "Y".into(),
        16 => "Z".into(),
        17 => "L".into(),
        18 => "R".into(),
        n => format!("button {n}"),
    }
}

pub const VEHICLES: [&str; 3] = ["Boat", "Ship", "Airship"];

fn pick<'s>(names: &[&'s str], i: i64) -> &'s str {
    usize::try_from(i).ok().and_then(|i| names.get(i)).copied().unwrap_or("?")
}

/// "+ 5" / "- Variable [0003: name]" from (operation, operand type, operand).
fn amount(cx: &Ctx, op: i64, otype: i64, v: i64) -> String {
    let sign = if op == 0 { "+" } else { "-" };
    if otype == 0 {
        format!("{sign} {v}")
    } else {
        format!("{sign} Variable {}", cx.slot(Kind::Variable, v))
    }
}

/// An actor target of 311-318: fixed (0 = entire party) or by variable.
fn actor_target(cx: &Ctx, by_var: i64, id: i64) -> String {
    match (by_var, id) {
        (0, 0) => "Entire Party".into(),
        (0, n) => cx.obj(Kind::Actor, n),
        (_, n) => format!("Variable {}", cx.slot(Kind::Variable, n)),
    }
}

fn enemy_target(i: i64) -> String {
    if i < 0 {
        "Entire Troop".into()
    } else {
        format!("#{} enemy", i + 1)
    }
}

fn condition(p: &[Value], cx: &Ctx) -> String {
    let i = |k| int(p, k);
    match i(0) {
        0 => format!("Switch {} == {}", cx.slot(Kind::Switch, i(1)), pick(&SWITCH_OPS, i(2))),
        1 => {
            let rhs = if i(2) == 0 { i(3).to_string() } else { format!("Variable {}", cx.slot(Kind::Variable, i(3))) };
            format!("Variable {} {} {rhs}", cx.slot(Kind::Variable, i(1)), pick(&COMPARE, i(4)))
        }
        2 => format!("Self Switch {} == {}", string(p, 1), pick(&SWITCH_OPS, i(2))),
        3 => format!("Timer {} {} min {} sec", if i(2) == 0 { ">=" } else { "<=" }, i(1) / 60, i(1) % 60),
        4 => {
            let who = cx.obj(Kind::Actor, i(1));
            match i(2) {
                0 => format!("{who} is in the party"),
                1 => format!("{who}'s name is \"{}\"", string(p, 3)),
                2 => format!("{who} is {}", cx.obj(Kind::Class, i(3))),
                3 => format!("{who} has learned {}", cx.obj(Kind::Skill, i(3))),
                4 => format!("{who} has {} equipped", cx.obj(Kind::Weapon, i(3))),
                5 => format!("{who} has {} equipped", cx.obj(Kind::Armor, i(3))),
                6 => format!("{who} is {} inflicted", cx.obj(Kind::State, i(3))),
                n => format!("{who} (test {n})"),
            }
        }
        5 => match i(2) {
            0 => format!("{} appeared", enemy_target(i(1))),
            _ => format!("{} is {} inflicted", enemy_target(i(1)), cx.obj(Kind::State, i(3))),
        },
        6 => format!("{} is facing {}", character(i(1)), direction(i(2))),
        7 => format!("Gold {} {}", pick(&[">=", "<=", "<"], i(2)), i(1)),
        8 => format!("Party has {}", cx.obj(Kind::Item, i(1))),
        9 | 10 => {
            let kind = if i(0) == 9 { Kind::Weapon } else { Kind::Armor };
            let eq = if boolean(p, 2) { " (include equipment)" } else { "" };
            format!("Party has {}{eq}", cx.obj(kind, i(1)))
        }
        11 => format!("Button {} is being pressed", button(i(1))),
        12 => format!("Script: {}", one_line(&string(p, 1))),
        13 => format!("{} is being driven", pick(&VEHICLES, i(1))),
        n => format!("(condition type {n}) {}", crate::commands::brief(&Value::Array(p.to_vec()), 60)),
    }
}

fn operand(p: &[Value], cx: &Ctx) -> String {
    let i = |k| int(p, k);
    match i(3) {
        0 => i(4).to_string(),
        1 => format!("Variable {}", cx.slot(Kind::Variable, i(4))),
        2 => format!("Random {}..{}", i(4), i(5)),
        3 => {
            let (t, a, b) = (i(4), i(5), i(6));
            match t {
                0 => format!("Number of {}", cx.obj(Kind::Item, a)),
                1 => format!("Number of {}", cx.obj(Kind::Weapon, a)),
                2 => format!("Number of {}", cx.obj(Kind::Armor, a)),
                3 => format!("{}'s {}", cx.obj(Kind::Actor, a), pick(&ACTOR_DATA, b)),
                4 => format!("{}'s {}", enemy_target(a), pick(&ENEMY_DATA, b)),
                5 => format!("{}'s {}", character(a), pick(&["Map X", "Map Y", "Direction", "Screen X", "Screen Y"], b)),
                6 => format!("Party member #{}'s actor ID", a + 1),
                7 => pick(&OTHER_DATA, a).to_string(),
                n => format!("(game data {n}, {a}, {b})"),
            }
        }
        4 => format!("Script: {}", one_line(&string(p, 4))),
        n => format!("(operand type {n})"),
    }
}

const ACTOR_DATA: [&str; 12] = ["Level", "EXP", "HP", "MP", "Max HP", "Max MP", "Attack", "Defense", "M.Attack", "M.Defense", "Agility", "Luck"];
const ENEMY_DATA: [&str; 10] = ["HP", "MP", "Max HP", "Max MP", "Attack", "Defense", "M.Attack", "M.Defense", "Agility", "Luck"];
const OTHER_DATA: [&str; 8] = ["Map ID", "Party Members", "Gold", "Steps", "Play Time", "Timer", "Save Count", "Battle Count"];
pub const PARAMS: [&str; 8] = ["Max HP", "Max MP", "Attack", "Defense", "M.Attack", "M.Defense", "Agility", "Luck"];

fn move_command(v: Option<&Value>) -> String {
    let c = v.and_then(|v| v.ivar("@code")).and_then(Value::as_int).unwrap_or(-1);
    let p = v.and_then(|v| v.ivar("@parameters")).and_then(Value::as_array).unwrap_or(&[]);
    const NAMES: [&str; 46] = [
        "(end)", "Move Down", "Move Left", "Move Right", "Move Up", "Move Lower Left", "Move Lower Right",
        "Move Upper Left", "Move Upper Right", "Move at Random", "Move toward Player", "Move away from Player",
        "1 Step Forward", "1 Step Backward", "Jump", "Wait", "Turn Down", "Turn Left", "Turn Right", "Turn Up",
        "Turn 90° Right", "Turn 90° Left", "Turn 180°", "Turn 90° Right or Left", "Turn at Random",
        "Turn toward Player", "Turn away from Player", "Switch ON", "Switch OFF", "Change Speed",
        "Change Frequency", "Walking Animation ON", "Walking Animation OFF", "Stepping Animation ON",
        "Stepping Animation OFF", "Direction Fix ON", "Direction Fix OFF", "Through ON", "Through OFF",
        "Transparent ON", "Transparent OFF", "Change Graphic", "Change Opacity", "Change Blending", "Play SE", "Script",
    ];
    let name = usize::try_from(c).ok().and_then(|i| NAMES.get(i)).copied().unwrap_or("?");
    match c {
        14 => format!("{name}: {}, {}", int(p, 0), int(p, 1)),
        15 | 29 | 30 | 42 | 43 => format!("{name}: {}", int(p, 0)),
        27 | 28 => format!("{name}: {:04}", int(p, 0)),
        41 => format!("{name}: {} ({})", string(p, 0), int(p, 1)),
        44 => format!("{name}: {}", audio(p.first())),
        45 => format!("{name}: {}", one_line(&string(p, 0))),
        _ => name.to_string(),
    }
}

/// The description of one command line, without its indent.
pub fn describe(code: i64, p: &[Value], cx: &Ctx) -> String {
    let label = crate::commands::label(code);
    let i = |k| int(p, k);
    let s = |k| string(p, k);
    let b = |k| boolean(p, k);
    let wait = |k| if boolean(p, k) { " (Wait)" } else { "" };
    let on_off = |v: i64| if v == 0 { "ON" } else { "OFF" };
    let enable = |v: i64| if v == 0 { "Disable" } else { "Enable" };
    match code {
        0 => String::new(),
        101 => {
            let face = if s(0).is_empty() { "None".to_string() } else { format!("{}({})", s(0), i(1)) };
            format!("Text: {face}, {}, {}", pick(&BACKGROUNDS, i(2)), pick(&POSITIONS, i(3)))
        }
        401 | 405 => cx.text(&s(0)),
        408 | 655 => s(0),
        102 => {
            let names: Vec<String> = p
                .first()
                .and_then(Value::as_array)
                .unwrap_or(&[])
                .iter()
                .map(|v| cx.text(&String::from_utf8_lossy(v.as_bytes().unwrap_or(&[]))))
                .collect();
            let cancel = match i(1) {
                0 => "Disallow".to_string(),
                cmdedit::CANCEL_BRANCH => "Branch".to_string(),
                n => names.get(n as usize - 1).cloned().unwrap_or_else(|| format!("choice {n}")),
            };
            format!("Show Choices: {} (cancel: {cancel})", names.join(", "))
        }
        402 => format!("When [{}]", cx.text(&s(1))),
        403 => "When Cancel".into(),
        404 | 412 | 604 => "Branch End".into(),
        103 => format!("Input Number: {}, {} digits", cx.slot(Kind::Variable, i(0)), i(1)),
        104 => format!("Select Key Item: {}", cx.slot(Kind::Variable, i(0))),
        105 => format!("Show Scrolling Text: speed {}{}", i(0), if b(1) { ", no fast forward" } else { "" }),
        108 => format!("Comment: {}", s(0)),
        111 => format!("If: {}", condition(p, cx)),
        411 => "Else".into(),
        112 => "Loop".into(),
        413 => "Repeat Above".into(),
        113 | 115 | 206 | 214 | 217 | 221 | 222 | 243 | 244 | 251 | 340 | 351 | 352 | 353 | 354 => label,
        117 => format!("Call Common Event: {}", cx.obj(Kind::CommonEvent, i(0))),
        118 => format!("Label: {}", s(0)),
        119 => format!("Jump to Label: {}", s(0)),
        121 => format!("Control Switches: {} = {}", cx.range(Kind::Switch, i(0), i(1)), on_off(i(2))),
        122 => format!("Control Variables: {} {} {}", cx.range(Kind::Variable, i(0), i(1)), pick(&VAR_OPS, i(2)), operand(p, cx)),
        123 => format!("Control Self Switch: {} = {}", s(0), on_off(i(1))),
        124 => {
            if i(0) == 0 {
                format!("Control Timer: Start, {} min {} sec", i(1) / 60, i(1) % 60)
            } else {
                "Control Timer: Stop".into()
            }
        }
        125 => format!("Change Gold: {}", amount(cx, i(0), i(1), i(2))),
        126..=128 => {
            let kind = [Kind::Item, Kind::Weapon, Kind::Armor][(code - 126) as usize];
            let eq = if code > 126 && b(4) { " (include equipment)" } else { "" };
            format!("{label}: {} {}{eq}", cx.obj(kind, i(0)), amount(cx, i(1), i(2), i(3)))
        }
        129 => {
            let init = if i(1) == 0 && i(2) != 0 { ", Initialize" } else { "" };
            format!("Change Party Member: {} {}{init}", if i(1) == 0 { "Add" } else { "Remove" }, cx.obj(Kind::Actor, i(0)))
        }
        132 | 133 | 241 | 245 | 249 | 250 => format!("{label}: {}", audio(p.first())),
        134..=137 => format!("{label}: {}", enable(i(0))),
        138 => {
            let q = quad(p.first());
            format!("{label}: ({}, {}, {})", q[0], q[1], q[2])
        }
        201 => {
            let mut out = if i(0) == 0 {
                format!("Transfer Player: {} ({}, {})", cx.map(i(1)), i(2), i(3))
            } else {
                let v = |k| cx.slot(Kind::Variable, i(k));
                format!("Transfer Player: Variable {}{}{}", v(1), v(2), v(3))
            };
            if i(4) != 0 {
                out.push_str(&format!(", {}", direction(i(4))));
            }
            if i(5) != 0 {
                out.push_str(&format!(", Fade: {}", pick(&FADES, i(5))));
            }
            out
        }
        202 => {
            let at = if i(1) == 0 {
                format!("{} ({}, {})", cx.map(i(2)), i(3), i(4))
            } else {
                format!("Variable {}{}{}", cx.slot(Kind::Variable, i(2)), cx.slot(Kind::Variable, i(3)), cx.slot(Kind::Variable, i(4)))
            };
            format!("Set Vehicle Location: {}, {at}", pick(&VEHICLES, i(0)))
        }
        203 => {
            let who = character(i(0));
            let mut out = match i(1) {
                0 => format!("Set Event Location: {who}, ({}, {})", i(2), i(3)),
                1 => format!(
                    "Set Event Location: {who}, Variable {}{}",
                    cx.slot(Kind::Variable, i(2)),
                    cx.slot(Kind::Variable, i(3))
                ),
                _ => format!("Set Event Location: {who}, exchange with {}", character(i(2))),
            };
            if i(4) != 0 {
                out.push_str(&format!(", {}", direction(i(4))));
            }
            out
        }
        204 => format!("Scroll Map: {}, {}, speed {}", direction(i(0)), i(1), i(2)),
        205 => {
            let route = p.get(1);
            let flag = |n: &str| route.and_then(|r| r.ivar(n)).is_some_and(|v| matches!(v, Value::Bool(true)));
            let mut opts = Vec::new();
            if flag("@repeat") {
                opts.push("Repeat");
            }
            if flag("@skippable") {
                opts.push("Skip");
            }
            if flag("@wait") {
                opts.push("Wait");
            }
            let opts = if opts.is_empty() { String::new() } else { format!(" ({})", opts.join(", ")) };
            format!("Set Move Route: {}{opts}", character(i(0)))
        }
        505 => format!("$> {}", move_command(p.first())),
        211 => format!("Change Transparency: {}", on_off(i(0))),
        212 => format!("Show Animation: {}, {}{}", character(i(0)), cx.obj(Kind::Animation, i(1)), wait(2)),
        213 => format!("Show Balloon Icon: {}, balloon {}{}", character(i(0)), i(1), wait(2)),
        216 => format!("Change Player Followers: {}", on_off(i(0))),
        223 => {
            let q = quad(p.first());
            format!("Tint Screen: ({}, {}, {}, {}), {} frames{}", q[0], q[1], q[2], q[3], i(1), wait(2))
        }
        224 => {
            let q = quad(p.first());
            format!("Flash Screen: ({}, {}, {}, {}), {} frames{}", q[0], q[1], q[2], q[3], i(1), wait(2))
        }
        225 => format!("Shake Screen: power {}, speed {}, {} frames{}", i(0), i(1), i(2), wait(3)),
        230 => format!("Wait: {} frames", i(0)),
        231 => format!("Show Picture: {}, {}", i(0), s(1)),
        232 => format!("Move Picture: {}, {} frames{}", i(0), i(10), wait(11)),
        233 => format!("Rotate Picture: {}, speed {}", i(0), i(1)),
        234 => format!("Tint Picture: {}, {} frames{}", i(0), i(2), wait(3)),
        235 => format!("Erase Picture: {}", i(0)),
        236 => format!("Set Weather Effect: {}, power {}, {} frames{}", s(0), i(1), i(2), wait(3)),
        242 | 246 => format!("{label}: {} sec", i(0)),
        261 => format!("Play Movie: {}", s(0)),
        281 => format!("Change Map Name Display: {}", on_off(i(0))),
        282 => format!("Change Tileset: {}", i(0)),
        283 => format!("Change Battle Back: {} & {}", s(0), s(1)),
        284 => format!("Change Parallax: {}", s(0)),
        301 => {
            let what = match i(0) {
                0 => cx.obj(Kind::Troop, i(1)),
                1 => format!("Variable {}", cx.slot(Kind::Variable, i(1))),
                _ => "Same as Random Encounter".into(),
            };
            format!("Battle Processing: {what}")
        }
        601 => "If Win".into(),
        602 => "If Escape".into(),
        603 => "If Lose".into(),
        302 | 605 => {
            let kind = [Kind::Item, Kind::Weapon, Kind::Armor].get(i(0).clamp(0, 2) as usize).copied().unwrap_or(Kind::Item);
            let price = if i(2) == 0 { String::new() } else { format!(" ({} G)", i(3)) };
            let what = format!("{}{price}", cx.obj(kind, i(1)));
            if code == 302 {
                format!("Shop Processing: {what}{}", if b(4) { ", purchase only" } else { "" })
            } else {
                what
            }
        }
        303 => format!("Name Input Processing: {}, {} characters", cx.obj(Kind::Actor, i(0)), i(1)),
        311 | 312 | 315 | 316 => {
            let ko = if matches!(code, 311) && b(5) { " (Allow Knockout)" } else { "" };
            format!("{label}: {}, {}{ko}", actor_target(cx, i(0), i(1)), amount(cx, i(2), i(3), i(4)))
        }
        313 => format!(
            "Change State: {}, {} {}",
            actor_target(cx, i(0), i(1)),
            if i(2) == 0 { "+" } else { "-" },
            cx.obj(Kind::State, i(3))
        ),
        314 => format!("Recover All: {}", actor_target(cx, i(0), i(1))),
        317 => format!("Change Parameters: {}, {} {}", actor_target(cx, i(0), i(1)), pick(&PARAMS, i(2)), amount(cx, i(3), i(4), i(5))),
        318 => format!(
            "Change Skills: {}, {} {}",
            actor_target(cx, i(0), i(1)),
            if i(2) == 0 { "+" } else { "-" },
            cx.obj(Kind::Skill, i(3))
        ),
        319 => format!("Change Equipment: {}, slot {} = {}", cx.obj(Kind::Actor, i(0)), i(1), i(2)),
        320 | 324 => format!("{label}: {}, {}", cx.obj(Kind::Actor, i(0)), s(1)),
        321 => format!("Change Class: {}, {}", cx.obj(Kind::Actor, i(0)), cx.obj(Kind::Class, i(1))),
        322 => format!("Change Actor Graphic: {}, {}({}), {}({})", cx.obj(Kind::Actor, i(0)), s(1), i(2), s(3), i(4)),
        331 | 332 => format!("{label}: {}, {}", enemy_target(i(0)), amount(cx, i(1), i(2), i(3))),
        333 => format!("Change Enemy State: {}, {} {}", enemy_target(i(0)), if i(1) == 0 { "+" } else { "-" }, cx.obj(Kind::State, i(2))),
        334 => format!("Enemy Recover All: {}", enemy_target(i(0))),
        335 => format!("Enemy Appear: {}", enemy_target(i(0))),
        336 => format!("Enemy Transform: {}, {}", enemy_target(i(0)), cx.obj(Kind::Enemy, i(1))),
        355 => format!("Script: {}", s(0)),
        _ => {
            let params = crate::commands::brief(&Value::Array(p.to_vec()), 60);
            let params = params.trim_start_matches('[').trim_end_matches(']');
            if params.is_empty() {
                label
            } else {
                format!("{label}: {params}")
            }
        }
    }
}

/// Colour family of a line, after RPG Maker's list colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Plain,
    Message,
    Flow,
    Data,
    Movement,
    Effect,
    Scene,
    Comment,
    Script,
    End,
}

pub fn group(code: i64) -> Group {
    match code {
        0 => Group::End,
        101..=105 | 401..=405 => Group::Message,
        108 | 408 => Group::Comment,
        111..=119 | 411..=413 => Group::Flow,
        121..=129 | 311..=324 => Group::Data,
        201..=217 | 505 => Group::Movement,
        221..=261 => Group::Effect,
        301..=354 | 601..=605 => Group::Scene,
        355 | 655 => Group::Script,
        _ => Group::Plain,
    }
}

/// One shown line of a command list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub indent: usize,
    pub code: i64,
    /// Marker and description, as shown.
    pub text: String,
    /// The same without translations, when it differs (for a hover).
    pub original: Option<String>,
    pub group: Group,
}

fn marker(list: &[Value], i: usize) -> &'static str {
    match cmdedit::role(list, i) {
        cmdedit::Role::Head => "◆",
        cmdedit::Role::End => "◆",
        cmdedit::Role::Part(_) => "：",
    }
}

/// Every line of a list, ready to draw.
pub fn rows(list: &[Value], cx: &Ctx) -> Vec<Row> {
    list.iter()
        .enumerate()
        .map(|(i, c)| {
            let code = cmdedit::code(c);
            let p = cmdedit::params(c);
            let m = marker(list, i);
            // Continuation lines line up under their head's text.
            let pad = if cmdedit::continues(code).is_some() { "      " } else { "" };
            let text = format!("{m}{pad}{}", describe(code, p, cx));
            let original = cx.tr.map(|_| format!("{m}{pad}{}", describe(code, p, &cx.raw()))).filter(|o| *o != text);
            Row { indent: cmdedit::indent(c).clamp(0, 64) as usize, code, text, original, group: group(code) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmdedit::cmd;

    fn st(t: &str) -> Value {
        Value::Str(t.as_bytes().to_vec())
    }

    fn db() -> Db {
        let mut db = Db::default();
        db.set(Kind::Switch, vec![(1, "door".into()), (12, "lever".into())]);
        db.set(Kind::Variable, vec![(5, "count".into())]);
        db.set(Kind::CommonEvent, vec![(7, "helper".into())]);
        db.set(Kind::Map, vec![(10, "Field".into())]);
        db.set(Kind::Item, vec![(3, "Tonic".into())]);
        db.set(Kind::Actor, vec![(1, "Hero".into())]);
        db.set(Kind::Troop, vec![(4, "Slimes".into())]);
        db.set(Kind::State, vec![(2, "Sleep".into())]);
        db
    }

    fn d(code: i64, p: Vec<Value>) -> String {
        let db = db();
        describe(code, &p, &Ctx { db: &db, tr: None })
    }

    use Value::{Bool as B, Int as I};

    #[test]
    fn data_commands() {
        assert_eq!(d(121, vec![I(12), I(12), I(0)]), "Control Switches: [0012: lever] = ON");
        assert_eq!(d(121, vec![I(1), I(4), I(1)]), "Control Switches: [0001..0004] = OFF");
        assert_eq!(d(122, vec![I(5), I(5), I(1), I(0), I(3)]), "Control Variables: [0005: count] += 3");
        assert_eq!(d(122, vec![I(5), I(5), I(0), I(1), I(9)]), "Control Variables: [0005: count] = Variable [0009]");
        assert_eq!(d(122, vec![I(5), I(5), I(3), I(2), I(1), I(6)]), "Control Variables: [0005: count] *= Random 1..6");
        assert_eq!(d(122, vec![I(5), I(5), I(0), I(4), st("x + 1")]), "Control Variables: [0005: count] = Script: x + 1");
        assert_eq!(d(122, vec![I(5), I(5), I(0), I(3), I(7), I(2), I(0)]), "Control Variables: [0005: count] = Gold");
        assert_eq!(d(123, vec![st("B"), I(1)]), "Control Self Switch: B = OFF");
        assert_eq!(d(124, vec![I(0), I(90)]), "Control Timer: Start, 1 min 30 sec");
        assert_eq!(d(124, vec![I(1), I(0)]), "Control Timer: Stop");
        assert_eq!(d(125, vec![I(0), I(0), I(100)]), "Change Gold: + 100");
        assert_eq!(d(125, vec![I(1), I(1), I(5)]), "Change Gold: - Variable [0005: count]");
        assert_eq!(d(126, vec![I(3), I(0), I(0), I(2)]), "Change Items: 3 Tonic + 2");
        assert_eq!(d(127, vec![I(8), I(1), I(0), I(1), B(true)]), "Change Weapons: 8 - 1 (include equipment)");
        assert_eq!(d(129, vec![I(1), I(0), I(1)]), "Change Party Member: Add 1 Hero, Initialize");
        assert_eq!(d(129, vec![I(1), I(1), I(0)]), "Change Party Member: Remove 1 Hero");
        assert_eq!(d(134, vec![I(0)]), "Change Save Access: Disable");
        assert_eq!(d(135, vec![I(1)]), "Change Menu Access: Enable");
    }

    #[test]
    fn flow_commands() {
        assert_eq!(d(111, vec![I(0), I(12), I(0)]), "If: Switch [0012: lever] == ON");
        assert_eq!(d(111, vec![I(1), I(5), I(0), I(3), I(1)]), "If: Variable [0005: count] >= 3");
        assert_eq!(d(111, vec![I(1), I(5), I(1), I(6), I(5)]), "If: Variable [0005: count] != Variable [0006]");
        assert_eq!(d(111, vec![I(2), st("A"), I(1)]), "If: Self Switch A == OFF");
        assert_eq!(d(111, vec![I(3), I(125), I(1)]), "If: Timer <= 2 min 5 sec");
        assert_eq!(d(111, vec![I(4), I(1), I(0)]), "If: 1 Hero is in the party");
        assert_eq!(d(111, vec![I(4), I(1), I(6), I(2)]), "If: 1 Hero is 2 Sleep inflicted");
        assert_eq!(d(111, vec![I(7), I(50), I(2)]), "If: Gold < 50");
        assert_eq!(d(111, vec![I(8), I(3)]), "If: Party has 3 Tonic");
        assert_eq!(d(111, vec![I(9), I(2), B(true)]), "If: Party has 2 (include equipment)");
        assert_eq!(d(111, vec![I(6), I(-1), I(8)]), "If: Player is facing Up");
        assert_eq!(d(111, vec![I(11), I(13)]), "If: Button C is being pressed");
        assert_eq!(d(111, vec![I(12), st("a\nb")]), "If: Script: a b");
        assert_eq!(d(411, vec![]), "Else");
        assert_eq!(d(412, vec![]), "Branch End");
        assert_eq!(d(112, vec![]), "Loop");
        assert_eq!(d(413, vec![]), "Repeat Above");
        assert_eq!(d(113, vec![]), "Break Loop");
        assert_eq!(d(115, vec![]), "Exit Event Processing");
        assert_eq!(d(117, vec![I(7)]), "Call Common Event: 7 helper");
        assert_eq!(d(117, vec![I(99)]), "Call Common Event: 99");
        assert_eq!(d(118, vec![st("top")]), "Label: top");
        assert_eq!(d(119, vec![st("top")]), "Jump to Label: top");
        assert_eq!(d(230, vec![I(60)]), "Wait: 60 frames");
    }

    #[test]
    fn message_commands() {
        assert_eq!(d(101, vec![st("Face1"), I(2), I(1), I(2)]), "Text: Face1(2), Dim, Bottom");
        assert_eq!(d(101, vec![st(""), I(0), I(0), I(0)]), "Text: None, Normal, Top");
        assert_eq!(d(401, vec![st("Hello there")]), "Hello there");
        assert_eq!(d(102, vec![Value::Array(vec![st("Yes"), st("No")]), I(2)]), "Show Choices: Yes, No (cancel: No)");
        assert_eq!(d(102, vec![Value::Array(vec![st("Yes")]), I(5)]), "Show Choices: Yes (cancel: Branch)");
        assert_eq!(d(102, vec![Value::Array(vec![st("Yes")]), I(0)]), "Show Choices: Yes (cancel: Disallow)");
        assert_eq!(d(402, vec![I(0), st("Yes")]), "When [Yes]");
        assert_eq!(d(403, vec![]), "When Cancel");
        assert_eq!(d(404, vec![]), "Branch End");
        assert_eq!(d(103, vec![I(5), I(3)]), "Input Number: [0005: count], 3 digits");
        assert_eq!(d(108, vec![st("note")]), "Comment: note");
        assert_eq!(d(408, vec![st("more")]), "more");
        assert_eq!(d(355, vec![st("p 1")]), "Script: p 1");
        assert_eq!(d(655, vec![st("p 2")]), "p 2");
    }

    #[test]
    fn movement_screen_audio_scene() {
        assert_eq!(d(201, vec![I(0), I(10), I(12), I(8), I(0), I(0)]), "Transfer Player: Map 010 Field (12, 8)");
        assert_eq!(d(201, vec![I(0), I(11), I(1), I(2), I(2), I(1)]), "Transfer Player: Map 011 (1, 2), Down, Fade: White");
        assert_eq!(d(201, vec![I(1), I(5), I(6), I(7), I(0), I(0)]), "Transfer Player: Variable [0005: count][0006][0007]");
        assert_eq!(d(203, vec![I(0), I(0), I(3), I(4), I(0)]), "Set Event Location: This Event, (3, 4)");
        assert_eq!(d(203, vec![I(2), I(2), I(-1), I(0), I(4)]), "Set Event Location: Event 002, exchange with Player, Left");
        assert_eq!(d(211, vec![I(0)]), "Change Transparency: ON");
        assert_eq!(d(214, vec![]), "Erase Event");
        assert_eq!(d(221, vec![]), "Fadeout Screen");
        assert_eq!(d(222, vec![]), "Fadein Screen");
        let tone = make_quad("Tone", [-68.0, 0.0, 34.0, 0.0]);
        assert_eq!(d(223, vec![tone, I(60), B(true)]), "Tint Screen: (-68, 0, 34, 0), 60 frames (Wait)");
        let color = make_quad("Color", [255.0, 255.0, 255.0, 170.0]);
        assert_eq!(d(224, vec![color, I(8), B(false)]), "Flash Screen: (255, 255, 255, 170), 8 frames");
        assert_eq!(d(225, vec![I(5), I(5), I(30), B(true)]), "Shake Screen: power 5, speed 5, 30 frames (Wait)");
        let se = Value::Object {
            class: "RPG::SE".into(),
            ivars: vec![("@name".into(), st("Bell")), ("@volume".into(), I(80)), ("@pitch".into(), I(100))],
        };
        assert_eq!(d(250, vec![se]), "Play SE: Bell (80, 100)");
        let none = Value::Object { class: "RPG::BGM".into(), ivars: vec![("@name".into(), st(""))] };
        assert_eq!(d(241, vec![none]), "Play BGM: (None)");
        assert_eq!(d(242, vec![I(3)]), "Fadeout BGM: 3 sec");
        assert_eq!(d(301, vec![I(0), I(4), B(true), B(false)]), "Battle Processing: 4 Slimes");
        assert_eq!(d(301, vec![I(2), I(0), B(false), B(false)]), "Battle Processing: Same as Random Encounter");
        assert_eq!(d(302, vec![I(0), I(3), I(1), I(50), B(true)]), "Shop Processing: 3 Tonic (50 G), purchase only");
        assert_eq!(d(605, vec![I(0), I(3), I(0), I(0)]), "3 Tonic");
        assert_eq!(d(311, vec![I(0), I(0), I(1), I(0), I(10), B(true)]), "Change HP: Entire Party, - 10 (Allow Knockout)");
        assert_eq!(d(312, vec![I(0), I(1), I(0), I(1), I(5)]), "Change MP: 1 Hero, + Variable [0005: count]");
        assert_eq!(d(313, vec![I(0), I(1), I(0), I(2)]), "Change State: 1 Hero, + 2 Sleep");
        assert_eq!(d(314, vec![I(0), I(0)]), "Recover All: Entire Party");
    }

    #[test]
    fn unknown_codes_fall_back_to_params() {
        assert_eq!(d(999, vec![I(1), st("x")]), "Command 999: 1, \"x\"");
        assert_eq!(d(999, vec![]), "Command 999");
        assert_eq!(d(231, vec![]), "Show Picture: 0, ");
        // Wrong types never panic.
        for code in [101, 102, 111, 122, 201, 205, 302, 311, 505] {
            let _ = d(code, vec![st("x"), Value::Nil, B(true)]);
            let _ = d(code, vec![]);
        }
    }

    #[test]
    fn rows_translate_and_keep_the_original() {
        let mut tr = Table::default();
        tr.parse("lever\tLEVER\nHi\tHello\n");
        let db = db();
        let list = vec![
            cmd(121, 0, vec![I(12), I(12), I(0)]),
            cmd(101, 0, vec![st(""), I(0), I(0), I(2)]),
            cmd(401, 0, vec![st("Hi")]),
            cmd(111, 0, vec![I(0), I(1), I(0)]),
            cmd(0, 1, vec![]),
            cmd(412, 0, vec![]),
            cmd(0, 0, vec![]),
        ];
        let r = rows(&list, &Ctx { db: &db, tr: Some(&tr) });
        assert_eq!(r[0].text, "◆Control Switches: [0012: LEVER] = ON");
        assert_eq!(r[0].original.as_deref(), Some("◆Control Switches: [0012: lever] = ON"));
        assert_eq!(r[2].text, "：      Hello");
        assert_eq!(r[3].original, None, "untranslated lines have no separate original");
        assert_eq!((r[4].indent, r[4].text.as_str()), (1, "◆"));
        assert_eq!(r[5].text, "：Branch End");
        let plain = rows(&list, &Ctx { db: &db, tr: None });
        assert_eq!(plain[0].text, "◆Control Switches: [0012: lever] = ON");
        assert!(plain.iter().all(|r| r.original.is_none()));
    }

    #[test]
    fn db_loads_system_and_object_lists() {
        let obj = |id: i64, name: &str| Value::Object {
            class: "RPG::Item".into(),
            ivars: vec![("@id".into(), I(id)), ("@name".into(), st(name))],
        };
        let mut read = |path: &str| -> Option<Value> {
            match path {
                "Data/System.rvdata2" => Some(Value::Object {
                    class: "RPG::System".into(),
                    ivars: vec![
                        ("@switches".into(), Value::Array(vec![Value::Nil, st("s1"), st("s2")])),
                        ("@variables".into(), Value::Array(vec![Value::Nil, st("v1")])),
                    ],
                }),
                "Data/Items.rvdata2" => Some(Value::Array(vec![Value::Nil, obj(1, "a"), obj(2, "b")])),
                _ => None,
            }
        };
        let db = Db::load(&mut read, &[(3, "m".into())]);
        assert_eq!(db.name(Kind::Switch, 2), Some("s2"));
        assert_eq!(db.name(Kind::Variable, 1), Some("v1"));
        assert_eq!(db.name(Kind::Item, 2), Some("b"));
        assert_eq!(db.name(Kind::Map, 3), Some("m"));
        assert_eq!(db.name(Kind::Actor, 1), None);
        assert_eq!(db.list(Kind::Switch).len(), 2);
    }
}
