//! `--script "<ops>"`: a test hook that edits the opened map without a
//! mouse, so painting can be checked in `--shot` screenshots.
//!
//! Ops are separated by `;`. Coordinates are `x,y`; tile ids are numbers
//! (autotiles may be any id of the kind). Each painting op is one undo step.
//!
//! ```text
//! layer 1|2|3|auto        choose the layer for following ops
//! paint x,y id            pencil one tile
//! stroke id x,y x,y ...   pencil several tiles as one stroke
//! rect x0,y0 x1,y1 id     rectangle fill
//! fill x,y id             flood fill
//! erase x,y               eraser
//! shadow x,y q on|off     shadow quarter q (0 TL, 1 TR, 2 BL, 3 BR)
//! region x,y n            region id
//! move ev x,y             move an event
//! dup ev x,y              duplicate an event to x,y
//! delete ev               delete an event
//! select ev               select an event
//! tileset map|N          tiles of following paint ops come from tileset N
//!                         (another tileset paints on an extra layer)
//! target map|I            eraser/eyedropper work on extra layer I (0 = the
//!                         lowest) or the map's own layers
//! pick x,y                eyedropper (switches the tileset as it does)
//! addlayer N              add an empty extra layer of tileset N
//! dellayer I              delete extra layer I
//! renamelayer I NAME      rename extra layer I
//! graphic ev page NAME INDEX DIR PATTERN   set an event page's character
//! graphic ev page tile ID set an event page's graphic to a tile
//! graphic ev page none    clear it
//! light add x,y [PRESET]  add a light at tile x,y (fractions allowed);
//!                         PRESET: torch, lantern, candle, glow, or window
//!                         (adds a window there, as `window add` does)
//! light lantern           add a lantern following the player
//! light clear             remove every light, rule and lighting setting
//! light move N x,y        move light N (1 = the first)
//! light set N key=value.. change settings, named as in the light file
//!                         (cone=dir,spread[,soft]|none, shadows=on|off|inherit,
//!                         follow=player|none|ID, offset=x,y, switch=N|none,
//!                         height=H, sprite=none|NAME[,INDEX[,DIR[,on|off]]])
//! light map key=value..   map-wide settings, named as in the light file:
//!                         ambient=#rrggbb, darkness, glow, shadows=on|off,
//!                         occluders=walls|impassable|none, shadow_length,
//!                         bounce, bloom, relief, contact, exposure,
//!                         saturation, contrast, character_shadows=on|off
//! window add x,y [key=value..]  add a window with its bottom-left corner on
//!                         wall tile x,y (arched, 1x1, drop 0, length 5) and
//!                         select it; settings as for `window set`
//! window set N key=value.. change window N (1 = the first): id, x, y,
//!                         width, height, drop, length, intensity,
//!                         style=arched|square|slit|round|none,
//!                         direction=DEG|sky, color=#rrggbb|sky,
//!                         shadows=on|off|inherit, switch=N|none
//! window move N x,y       move window N's bottom-left corner
//! window delete N         remove window N
//! window select [add] N..|all|none  select windows (with `add`: as
//!                         well as what is selected)
//! sky key=value..         the map's sky: color=#rrggbb, intensity,
//!                         direction (degrees travelled, 90 = down),
//!                         outdoor=on|off, shadows=on|off; or a preset:
//!                         sky day|overcast|dusk|night|none
//! light delete N          remove light N
//! light select [add] N..|all|none   select lights for the Details panel
//!                         (several: it edits them together)
//! light player x,y        where lights following the player are previewed
//! ambient #rrggbb         the map's ambient colour; or a preset:
//!                         ambient sources (black outside sources) | clear
//! darkness D              0..1
//! lighting on|off         the viewport's lighting preview
//! music bgm|bgs NAME [VOL [PITCH]]   the track the map starts on entry
//! music bgm|bgs keep|none            leave what plays / stop it
//! undo / redo / save
//! revert                  ask to revert the map (shows the confirmation)
//! play                    save and start the game (it is stopped when the
//!                         editor exits; `--shot` waits ~3 s for its output)
//! ```

use crate::lights::{Ambient, Preset, SkyPreset};
use crate::tools::{LayerSel, Target};

/// Light ops (see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum LightOp {
    Add { at: (f32, f32), preset: Option<Preset> },
    Lantern,
    /// Every light, rule and map setting back to the defaults.
    Clear,
    Move { n: usize, to: (f32, f32) },
    Set { n: usize, settings: Vec<(String, String)> },
    Delete(usize),
    /// `n` None: all of them. `add`: keep what is selected.
    Select { n: Option<Vec<usize>>, add: bool },
    Player((f32, f32)),
    Ambient([u8; 3]),
    AmbientPreset(Ambient),
    Darkness(f32),
    Preview(bool),
    /// `light map key=value..`
    Map(Vec<(String, String)>),
    WindowAdd { at: (f32, f32), settings: Vec<(String, String)> },
    WindowSet { n: usize, settings: Vec<(String, String)> },
    WindowMove { n: usize, to: (f32, f32) },
    WindowDelete(usize),
    WindowSelect { n: Option<Vec<usize>>, add: bool },
    Sky(Vec<(String, String)>),
    SkyPreset(SkyPreset),
}

/// An event page graphic as the picker writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphicSpec {
    pub tile_id: i32,
    pub character_name: String,
    pub character_index: i32,
    pub direction: i32,
    pub pattern: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Layer(LayerSel),
    Stroke { id: i16, points: Vec<(usize, usize)> },
    Rect { a: (usize, usize), b: (usize, usize), id: i16 },
    Fill { at: (usize, usize), id: i16 },
    Erase((usize, usize)),
    Shadow { at: (usize, usize), quarter: usize, on: bool },
    Region { at: (usize, usize), region: u8 },
    Move { event: u32, to: (i32, i32) },
    Dup { event: u32, to: (i32, i32) },
    Delete(u32),
    Select(u32),
    Tileset(Option<usize>),
    Target(Target),
    Pick((usize, usize)),
    AddLayer(usize),
    DelLayer(usize),
    RenameLayer(usize, String),
    Graphic { event: u32, page: usize, graphic: GraphicSpec },
    Light(LightOp),
    Music(crate::music::Track, crate::music::Play),
    Undo,
    Redo,
    Save,
    Play,
    Revert,
}

fn point(s: &str) -> Result<(usize, usize), String> {
    let (x, y) = s.split_once(',').ok_or(format!("expected x,y, found {s:?}"))?;
    Ok((x.trim().parse().map_err(|_| format!("bad x in {s:?}"))?, y.trim().parse().map_err(|_| format!("bad y in {s:?}"))?))
}

fn ipoint(s: &str) -> Result<(i32, i32), String> {
    let (x, y) = point(s)?;
    Ok((x as i32, y as i32))
}

fn fpoint(s: &str) -> Result<(f32, f32), String> {
    let (x, y) = s.split_once(',').ok_or(format!("expected x,y, found {s:?}"))?;
    let f = |v: &str| v.trim().parse::<f32>().ok().filter(|n| n.is_finite()).ok_or(format!("bad number in {s:?}"));
    Ok((f(x)?, f(y)?))
}

/// `key=value` words, each checked by `check` on a scratch value.
fn pairs<T>(words: &[&str], mut scratch: T, check: impl Fn(&mut T, &str, &str) -> Result<(), String>) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for kv in words {
        let (k, v) = kv.split_once('=').ok_or(format!("expected key=value, found {kv:?}"))?;
        check(&mut scratch, k, v)?;
        out.push((k.to_string(), v.to_string()));
    }
    Ok(out)
}

fn window_op(args: &[&str], raw: &str) -> Result<LightOp, String> {
    use rgx_core::lights::WindowDef;
    let n = |s: &str| -> Result<usize, String> { s.parse().ok().filter(|&n| n > 0).ok_or(format!("bad window number {s:?} (1 = the first)")) };
    let check = crate::lights::set_window_key;
    Ok(match args {
        ["add", at, rest @ ..] => LightOp::WindowAdd { at: fpoint(at)?, settings: pairs(rest, WindowDef::default(), check)? },
        ["set", i, rest @ ..] if !rest.is_empty() => LightOp::WindowSet { n: n(i)?, settings: pairs(rest, WindowDef::default(), check)? },
        ["move", i, to] => LightOp::WindowMove { n: n(i)?, to: fpoint(to)? },
        ["delete", i] => LightOp::WindowDelete(n(i)?),
        ["select", rest @ ..] => {
            let (n, add) = select_args(rest, n, raw)?;
            LightOp::WindowSelect { n, add }
        }
        _ => return Err(format!("bad window op {raw:?}")),
    })
}

/// `[add] N..|all|none` of a `select` op (None: all).
fn select_args(args: &[&str], n: impl Fn(&str) -> Result<usize, String>, raw: &str) -> Result<(Option<Vec<usize>>, bool), String> {
    let (add, rest) = match args {
        ["add", rest @ ..] => (true, rest),
        rest => (false, rest),
    };
    Ok(match rest {
        [] => return Err(format!("`select` needs numbers, all or none: {raw:?}")),
        ["all"] => (None, add),
        ["none"] if !add => (Some(Vec::new()), false),
        nums => (Some(nums.iter().map(|s| n(s)).collect::<Result<_, _>>()?), add),
    })
}

fn sky_op(args: &[&str], raw: &str) -> Result<LightOp, String> {
    Ok(match args {
        [] => return Err(format!("`sky` takes a preset or key=value settings: {raw:?}")),
        [p] if !p.contains('=') => LightOp::SkyPreset(SkyPreset::from_name(p).ok_or(format!("unknown sky preset {p:?}: day, overcast, dusk, night or none"))?),
        rest => LightOp::Sky(pairs(rest, rgx_core::lights::Sky::default(), crate::lights::set_sky_key)?),
    })
}

fn light_op(args: &[&str], raw: &str) -> Result<LightOp, String> {
    let n = |s: &str| -> Result<usize, String> { s.parse().ok().filter(|&n| n > 0).ok_or(format!("bad light number {s:?} (1 = the first)")) };
    Ok(match args {
        ["add", at] => LightOp::Add { at: fpoint(at)?, preset: None },
        ["add", at, p] => LightOp::Add { at: fpoint(at)?, preset: Some(Preset::from_name(p).ok_or(format!("unknown preset {p:?}"))?) },
        ["lantern"] => LightOp::Lantern,
        ["clear"] => LightOp::Clear,
        ["move", i, to] => LightOp::Move { n: n(i)?, to: fpoint(to)? },
        ["set", i, rest @ ..] if !rest.is_empty() => {
            let mut settings = Vec::new();
            let mut check = rgx_core::lights::LightDef::default();
            for kv in rest {
                let (k, v) = kv.split_once('=').ok_or(format!("expected key=value, found {kv:?}"))?;
                crate::lights::set_key(&mut check, k, v)?;
                settings.push((k.to_string(), v.to_string()));
            }
            LightOp::Set { n: n(i)?, settings }
        }
        ["delete", i] => LightOp::Delete(n(i)?),
        ["select", rest @ ..] => {
            let (n, add) = select_args(rest, n, raw)?;
            LightOp::Select { n, add }
        }
        ["player", at] => LightOp::Player(fpoint(at)?),
        ["map", rest @ ..] if !rest.is_empty() => {
            LightOp::Map(pairs(rest, rgx_core::lights::LightFile::default(), crate::lights::set_map_key)?)
        }
        _ => return Err(format!("bad light op {raw:?}")),
    })
}

fn num<T: std::str::FromStr>(s: &str, what: &str) -> Result<T, String> {
    s.parse().map_err(|_| format!("bad {what} {s:?}"))
}

pub fn parse(script: &str) -> Result<Vec<Op>, String> {
    let mut ops = Vec::new();
    for raw in script.split(';') {
        let words: Vec<&str> = raw.split_whitespace().collect();
        let Some((&cmd, args)) = words.split_first() else { continue };
        let need = |n: usize| -> Result<(), String> {
            if args.len() == n {
                Ok(())
            } else {
                Err(format!("`{cmd}` takes {n} argument(s): {raw:?}"))
            }
        };
        let op = match cmd {
            "layer" => {
                need(1)?;
                Op::Layer(LayerSel::parse(args[0]).ok_or(format!("bad layer {:?}", args[0]))?)
            }
            "paint" => {
                need(2)?;
                Op::Stroke { id: num(args[1], "tile id")?, points: vec![point(args[0])?] }
            }
            "stroke" => {
                if args.len() < 2 {
                    return Err(format!("`stroke` takes an id and points: {raw:?}"));
                }
                Op::Stroke { id: num(args[0], "tile id")?, points: args[1..].iter().map(|p| point(p)).collect::<Result<_, _>>()? }
            }
            "rect" => {
                need(3)?;
                Op::Rect { a: point(args[0])?, b: point(args[1])?, id: num(args[2], "tile id")? }
            }
            "fill" => {
                need(2)?;
                Op::Fill { at: point(args[0])?, id: num(args[1], "tile id")? }
            }
            "erase" => {
                need(1)?;
                Op::Erase(point(args[0])?)
            }
            "shadow" => {
                need(3)?;
                let quarter: usize = num(args[1], "quarter")?;
                if quarter > 3 {
                    return Err(format!("quarter must be 0..3: {raw:?}"));
                }
                let on = match args[2] {
                    "on" => true,
                    "off" => false,
                    o => return Err(format!("expected on/off, found {o:?}")),
                };
                Op::Shadow { at: point(args[0])?, quarter, on }
            }
            "region" => {
                need(2)?;
                let region: u8 = num(args[1], "region")?;
                if region > 63 {
                    return Err(format!("region must be 0..63: {raw:?}"));
                }
                Op::Region { at: point(args[0])?, region }
            }
            "move" => {
                need(2)?;
                Op::Move { event: num(args[0], "event id")?, to: ipoint(args[1])? }
            }
            "dup" => {
                need(2)?;
                Op::Dup { event: num(args[0], "event id")?, to: ipoint(args[1])? }
            }
            "delete" => {
                need(1)?;
                Op::Delete(num(args[0], "event id")?)
            }
            "select" => {
                need(1)?;
                Op::Select(num(args[0], "event id")?)
            }
            "tileset" => {
                need(1)?;
                Op::Tileset(if args[0] == "map" { None } else { Some(num(args[0], "tileset id")?) })
            }
            "target" => {
                need(1)?;
                Op::Target(if args[0] == "map" { Target::Map } else { Target::Extra(num(args[0], "layer index")?) })
            }
            "pick" => {
                need(1)?;
                Op::Pick(point(args[0])?)
            }
            "addlayer" => {
                need(1)?;
                Op::AddLayer(num(args[0], "tileset id")?)
            }
            "dellayer" => {
                need(1)?;
                Op::DelLayer(num(args[0], "layer index")?)
            }
            "renamelayer" => {
                if args.len() < 2 {
                    return Err(format!("`renamelayer` takes an index and a name: {raw:?}"));
                }
                Op::RenameLayer(num(args[0], "layer index")?, args[1..].join(" "))
            }
            "graphic" => {
                if args.len() < 3 {
                    return Err(format!("`graphic` takes an event, a page and a graphic: {raw:?}"));
                }
                let event = num(args[0], "event id")?;
                let page: usize = num(args[1], "page")?;
                let page = page.checked_sub(1).ok_or("pages count from 1")?;
                let graphic = match args[2..] {
                    ["none"] => GraphicSpec { direction: 2, ..Default::default() },
                    ["tile", id] => GraphicSpec { tile_id: num(id, "tile id")?, direction: 2, ..Default::default() },
                    [name, index, dir, pattern] => GraphicSpec {
                        tile_id: 0,
                        character_name: name.to_string(),
                        character_index: num(index, "index")?,
                        direction: num(dir, "direction")?,
                        pattern: num(pattern, "pattern")?,
                    },
                    _ => return Err(format!("bad graphic in {raw:?}")),
                };
                Op::Graphic { event, page, graphic }
            }
            "light" => Op::Light(light_op(args, raw)?),
            "window" => Op::Light(window_op(args, raw)?),
            "sky" => Op::Light(sky_op(args, raw)?),
            "ambient" => {
                need(1)?;
                match Ambient::from_name(args[0]) {
                    Some(a) => Op::Light(LightOp::AmbientPreset(a)),
                    None => Op::Light(LightOp::Ambient(
                        rgx_core::lights::parse_hex(args[0]).ok_or(format!("bad ambient {:?}: #rrggbb or sources/clear", args[0]))?,
                    )),
                }
            }
            "darkness" => {
                need(1)?;
                Op::Light(LightOp::Darkness(num::<f32>(args[0], "darkness")?.clamp(0.0, 1.0)))
            }
            "lighting" => {
                need(1)?;
                Op::Light(LightOp::Preview(match args[0] {
                    "on" => true,
                    "off" => false,
                    o => return Err(format!("expected on/off, found {o:?}")),
                }))
            }
            "music" => {
                use crate::music::{Play, Track};
                let track = match args.first() {
                    Some(&"bgm") => Track::Bgm,
                    Some(&"bgs") => Track::Bgs,
                    _ => return Err(format!("`music` needs bgm or bgs: {raw:?}")),
                };
                let play = match &args[1..] {
                    ["keep"] => Play::Keep,
                    ["none"] => Play::Silence,
                    [name, rest @ ..] if rest.len() <= 2 => Play::File {
                        name: name.to_string(),
                        volume: rest.first().map_or(Ok(100), |v| num(v, "volume"))?,
                        pitch: rest.get(1).map_or(Ok(100), |v| num(v, "pitch"))?,
                    },
                    _ => return Err(format!("`music` takes a track and a file name, keep or none: {raw:?}")),
                };
                Op::Music(track, play)
            }
            "undo" => {
                need(0)?;
                Op::Undo
            }
            "redo" => {
                need(0)?;
                Op::Redo
            }
            "save" => {
                need(0)?;
                Op::Save
            }
            "play" => {
                need(0)?;
                Op::Play
            }
            "revert" => {
                need(0)?;
                Op::Revert
            }
            other => return Err(format!("unknown op {other:?}")),
        };
        ops.push(op);
    }
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ops() {
        let ops = parse("paint 5,5 2816; rect 2,2 6,4 2816;layer 3; stroke 7 1,1 2,1 ;fill 0,0 1536; save;; undo").unwrap();
        assert_eq!(
            ops,
            vec![
                Op::Stroke { id: 2816, points: vec![(5, 5)] },
                Op::Rect { a: (2, 2), b: (6, 4), id: 2816 },
                Op::Layer(LayerSel::L3),
                Op::Stroke { id: 7, points: vec![(1, 1), (2, 1)] },
                Op::Fill { at: (0, 0), id: 1536 },
                Op::Save,
                Op::Undo,
            ]
        );
        let ops = parse("shadow 1,2 3 on; region 4,4 63; move 3 7,8; dup 3 1,1; delete 2; erase 0,1; select 4; redo").unwrap();
        assert_eq!(ops[0], Op::Shadow { at: (1, 2), quarter: 3, on: true });
        assert_eq!(ops[1], Op::Region { at: (4, 4), region: 63 });
        assert_eq!(ops[2], Op::Move { event: 3, to: (7, 8) });
        assert_eq!(ops[3], Op::Dup { event: 3, to: (1, 1) });
        assert_eq!(ops[4], Op::Delete(2));
        assert_eq!(ops[5], Op::Erase((0, 1)));
        assert_eq!(ops[6], Op::Select(4));
        assert_eq!(ops[7], Op::Redo);
        assert_eq!(parse("play; revert").unwrap(), vec![Op::Play, Op::Revert]);
        let ops = parse("tileset 4; tileset map; target 1; target map; pick 2,3; addlayer 7; dellayer 0; renamelayer 1 Big trees").unwrap();
        assert_eq!(ops[0], Op::Tileset(Some(4)));
        assert_eq!(ops[1], Op::Tileset(None));
        assert_eq!(ops[2], Op::Target(Target::Extra(1)));
        assert_eq!(ops[3], Op::Target(Target::Map));
        assert_eq!(ops[4], Op::Pick((2, 3)));
        assert_eq!(ops[5], Op::AddLayer(7));
        assert_eq!(ops[6], Op::DelLayer(0));
        assert_eq!(ops[7], Op::RenameLayer(1, "Big trees".into()));
        let g = parse("graphic 3 1 Actor1 2 4 1; graphic 3 2 tile 300; graphic 3 1 none").unwrap();
        assert_eq!(
            g[0],
            Op::Graphic { event: 3, page: 0, graphic: GraphicSpec { tile_id: 0, character_name: "Actor1".into(), character_index: 2, direction: 4, pattern: 1 } }
        );
        assert_eq!(g[1], Op::Graphic { event: 3, page: 1, graphic: GraphicSpec { tile_id: 300, direction: 2, ..Default::default() } });
        assert!(parse("graphic 3 0 none").is_err());
        assert!(parse("tileset x").is_err());
        for bad in ["paint 5 2816", "paint 5,5", "rect 1,1 2816", "shadow 1,1 4 on", "region 1,1 64", "jump 1,1", "layer 9", "save now", "paint -1,0 5"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse("  ").unwrap(), vec![]);
        let l = parse("light add 3.5,4 torch; light set 1 radius=5 color=#ff8000 cone=90,40; light move 1 2,2; light delete 1; ambient #102030; ambient dungeon; darkness 0.8; lighting off; light lantern; light select none").unwrap();
        assert_eq!(l[0], Op::Light(LightOp::Add { at: (3.5, 4.0), preset: Some(Preset::Torch) }));
        assert_eq!(l[1], Op::Light(LightOp::Set { n: 1, settings: vec![("radius".into(), "5".into()), ("color".into(), "#ff8000".into()), ("cone".into(), "90,40".into())] }));
        assert_eq!(l[2], Op::Light(LightOp::Move { n: 1, to: (2.0, 2.0) }));
        assert_eq!(l[3], Op::Light(LightOp::Delete(1)));
        assert_eq!(l[4], Op::Light(LightOp::Ambient([0x10, 0x20, 0x30])));
        assert_eq!(l[5], Op::Light(LightOp::AmbientPreset(Ambient::Sources)));
        assert_eq!(l[6], Op::Light(LightOp::Darkness(0.8)));
        assert_eq!(l[7], Op::Light(LightOp::Preview(false)));
        assert_eq!(l[9], Op::Light(LightOp::Select { n: Some(vec![]), add: false }));
        let l = parse("light select 2 3; light select add 1; light select all").unwrap();
        assert_eq!(l[0], Op::Light(LightOp::Select { n: Some(vec![2, 3]), add: false }));
        assert_eq!(l[1], Op::Light(LightOp::Select { n: Some(vec![1]), add: true }));
        assert_eq!(l[2], Op::Light(LightOp::Select { n: None, add: false }));
        for bad in ["light select", "light select add", "light select add none", "light select 1 0", "light add 1", "light set 1 radius", "light set 1 colour=#000000", "light move 0 1,1", "light add 1,1 lamp", "ambient blue", "lighting maybe"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_window_sky_and_map_ops() {
        let s = |k: &str, v: &str| (k.to_string(), v.to_string());
        let ops = parse("window add 4,2; window add 5,2 width=2 style=square; window set 1 length=7 direction=sky color=#a0c0ff; window move 2 6.5,3; window delete 1; window select 2; window select none").unwrap();
        assert_eq!(ops[0], Op::Light(LightOp::WindowAdd { at: (4.0, 2.0), settings: vec![] }));
        assert_eq!(ops[1], Op::Light(LightOp::WindowAdd { at: (5.0, 2.0), settings: vec![s("width", "2"), s("style", "square")] }));
        assert_eq!(ops[2], Op::Light(LightOp::WindowSet { n: 1, settings: vec![s("length", "7"), s("direction", "sky"), s("color", "#a0c0ff")] }));
        assert_eq!(ops[3], Op::Light(LightOp::WindowMove { n: 2, to: (6.5, 3.0) }));
        assert_eq!(ops[4], Op::Light(LightOp::WindowDelete(1)));
        assert_eq!(ops[5], Op::Light(LightOp::WindowSelect { n: Some(vec![2]), add: false }));
        assert_eq!(ops[6], Op::Light(LightOp::WindowSelect { n: Some(vec![]), add: false }));
        let ops = parse("sky dusk; sky night; sky intensity=0.4 outdoor=on direction=120; light map bounce=0.7 exposure=1.2 character_shadows=off; ambient sources").unwrap();
        assert_eq!(ops[0], Op::Light(LightOp::SkyPreset(SkyPreset::Dusk)));
        assert_eq!(ops[1], Op::Light(LightOp::SkyPreset(SkyPreset::Night)));
        assert_eq!(ops[2], Op::Light(LightOp::Sky(vec![s("intensity", "0.4"), s("outdoor", "on"), s("direction", "120")])));
        assert_eq!(ops[3], Op::Light(LightOp::Map(vec![s("bounce", "0.7"), s("exposure", "1.2"), s("character_shadows", "off")])));
        assert_eq!(ops[4], Op::Light(LightOp::AmbientPreset(Ambient::Sources)));
        assert_eq!(parse("light set 1 height=2 sprite=!Flame,0,2,on").unwrap().len(), 1);
        for bad in [
            "window add", "window add 1", "window set 1", "window set 0 x=1", "window set 1 style=gothic", "window set 1 size=2",
            "window move 1", "window select x", "sky", "sky sunny", "sky outdoor=maybe", "sky colour=#000000",
            "light map", "light map bounce=lots", "light map fog=1", "light set 1 sprite=!Flame,9", "light set 1 sprite=!Flame,0,5",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
