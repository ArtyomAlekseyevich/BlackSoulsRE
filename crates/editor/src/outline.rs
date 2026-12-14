//! Finding maps in the Outliner: search matching, the search view of the
//! map tree, and the "game progression" order worked out from Transfer
//! Player commands.

use crate::rpg::TreeRow;
use rgx_formats::marshal::Value;
use std::collections::{HashMap, HashSet, VecDeque};

/// How the Outliner lists maps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapSort {
    /// The MapInfos hierarchy, as the RPG Maker editor shows it.
    #[default]
    Tree,
    Id,
    Name,
    /// Nearest to the start map first, counted in Transfer Player hops.
    Progression,
}

impl MapSort {
    pub const ALL: [MapSort; 4] = [MapSort::Tree, MapSort::Id, MapSort::Name, MapSort::Progression];

    pub fn label(self) -> &'static str {
        match self {
            MapSort::Tree => "Tree",
            MapSort::Id => "ID",
            MapSort::Name => "Name",
            MapSort::Progression => "Game progression",
        }
    }
}

// ---------------------------------------------------------------------------
// Search

/// Whether a map matches a search: the query (trimmed, case-insensitive)
/// is part of its id as the Outliner shows it ("007" or "7"), its
/// original name or its translated name. An empty query matches all.
pub fn matches(query: &str, id: u32, name: &str, shown: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    format!("{id:03}").contains(&q) || name.to_lowercase().contains(&q) || shown.to_lowercase().contains(&q)
}

/// Which tree rows a search shows: the matching ones and every ancestor
/// of one, so each result keeps its place in the hierarchy.
pub fn keep_with_ancestors(tree: &[TreeRow], matched: &[bool]) -> Vec<bool> {
    let mut keep = matched.to_vec();
    // Ancestors of the row being looked at, by depth.
    let mut path: Vec<usize> = Vec::new();
    for (i, r) in tree.iter().enumerate() {
        path.truncate(r.depth);
        if matched[i] {
            for &a in &path {
                keep[a] = true;
            }
        }
        path.push(i);
    }
    keep
}

// ---------------------------------------------------------------------------
// Progression

/// Something an event list does that leads elsewhere, in command order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Transfer Player to a map given directly.
    Transfer(u32),
    /// Call Common Event.
    Call(u32),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommonEvent {
    pub id: u32,
    /// Autorun or parallel: runs without being called.
    pub automatic: bool,
    pub links: Vec<Link>,
}

/// The links in one event command list (`@list`, an Array of
/// `RPG::EventCommand`). Transfers by variables are skipped: where they
/// go is only known while playing.
pub fn list_links(list: Option<&Value>, out: &mut Vec<Link>) {
    for cmd in list.and_then(Value::as_array).unwrap_or(&[]) {
        let params = cmd.ivar("@parameters").and_then(Value::as_array).unwrap_or(&[]);
        let param = |i: usize| params.get(i).and_then(Value::as_int);
        let id = |v: Option<i64>| v.and_then(|v| u32::try_from(v).ok()).filter(|&v| v > 0);
        match cmd.ivar("@code").and_then(Value::as_int) {
            Some(201) if param(0) == Some(0) => out.extend(id(param(1)).map(Link::Transfer)),
            Some(117) => out.extend(id(param(0)).map(Link::Call)),
            _ => {}
        }
    }
}

/// The links of a map (`RPG::Map`), events by id, then pages in order.
pub fn map_links(map: &Value) -> Vec<Link> {
    let mut events: Vec<(i64, &Value)> = match map.ivar("@events") {
        Some(Value::Hash(pairs)) => pairs.iter().map(|(k, e)| (k.as_int().unwrap_or(i64::MAX), e)).collect(),
        _ => Vec::new(),
    };
    events.sort_by_key(|(id, _)| *id);
    let mut out = Vec::new();
    for (_, e) in events {
        for page in e.ivar("@pages").and_then(Value::as_array).unwrap_or(&[]) {
            list_links(page.ivar("@list"), &mut out);
        }
    }
    out
}

/// `CommonEvents.rvdata2`: an Array of `RPG::CommonEvent` (index 0 nil).
pub fn common_events(v: &Value) -> Vec<CommonEvent> {
    let mut out = Vec::new();
    for ce in v.as_array().unwrap_or(&[]) {
        let Some(id) = ce.ivar("@id").and_then(Value::as_int).and_then(|i| u32::try_from(i).ok()) else { continue };
        let mut links = Vec::new();
        list_links(ce.ivar("@list"), &mut links);
        let trigger = ce.ivar("@trigger").and_then(Value::as_int).unwrap_or(0);
        out.push(CommonEvent { id, automatic: matches!(trigger, 1 | 2), links });
    }
    out
}

/// A common event that transfers to at least this many different maps is
/// a hub (a travel menu): it is not a way forward, it lists the areas.
pub const HUB_TARGETS: usize = 5;

/// A map's place in the game progression order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub id: u32,
    /// Which area it was reached in: 0 from the start map, then one per
    /// hub destination. `None`: nothing leads here.
    pub area: Option<usize>,
    /// Transfers from the area's first map.
    pub depth: usize,
}

/// The maps a common event transfers to itself, in order, without repeats.
fn own_targets(ce: &CommonEvent) -> Vec<u32> {
    let mut seen = HashSet::new();
    ce.links.iter().filter_map(|l| match l {
        Link::Transfer(m) if seen.insert(*m) => Some(*m),
        _ => None,
    }).collect()
}

/// Where each map sits in the game, grouped by area.
///
/// Links are each map's transfers, a called common event's transfers
/// counting as the caller's (and an automatic common event's as the start
/// map's) — except hubs (see [`HUB_TARGETS`]): a travel menu is not a way
/// forward, it names the areas. The start map and each hub destination,
/// in the hub's command order (the order the menu offers them), each
/// begin an area; a breadth-first search from all of them at once gives
/// every map to the nearest one (the earlier area on a tie). The result
/// lists area by area, each in the order its maps were reached, so ties
/// keep event order; maps nothing reaches follow by id. Only ids in
/// `known` are listed.
pub fn progression(
    start: Option<u32>,
    maps: &HashMap<u32, Vec<Link>>,
    commons: &[CommonEvent],
    known: &[u32],
) -> Vec<Placed> {
    let known_set: HashSet<u32> = known.iter().copied().collect();
    let by_id: HashMap<u32, &CommonEvent> = commons.iter().map(|c| (c.id, c)).collect();
    let mut hubs: Vec<&CommonEvent> = commons.iter().filter(|c| own_targets(c).len() >= HUB_TARGETS).collect();
    hubs.sort_by_key(|c| c.id);
    let hub_ids: HashSet<u32> = hubs.iter().map(|c| c.id).collect();
    // The maps a list of links reaches, in order, through any common events it calls.
    let targets = |links: &[Link]| -> Vec<u32> {
        let mut out = Vec::new();
        let mut called = HashSet::new();
        // Depth-first so a call's transfers come where the call is.
        let mut pending: Vec<std::slice::Iter<Link>> = vec![links.iter()];
        while let Some(it) = pending.last_mut() {
            match it.next() {
                Some(Link::Transfer(m)) => out.push(*m),
                Some(Link::Call(c)) => {
                    if !hub_ids.contains(c) && called.insert(*c) {
                        if let Some(ce) = by_id.get(c) {
                            pending.push(ce.links.iter());
                        }
                    }
                }
                None => {
                    pending.pop();
                }
            }
        }
        out
    };
    let auto: Vec<Link> = commons.iter().filter(|c| c.automatic).map(|c| Link::Call(c.id)).collect();
    let seeds = start.into_iter().chain(hubs.iter().flat_map(|h| own_targets(h)));
    let mut reached: HashMap<u32, (usize, usize)> = HashMap::new();
    // Maps in the order they are reached.
    let mut found: Vec<u32> = Vec::new();
    let mut queue = VecDeque::new();
    for seed in seeds {
        if known_set.contains(&seed) && !reached.contains_key(&seed) {
            let area = queue.len();
            reached.insert(seed, (area, 0));
            found.push(seed);
            queue.push_back(seed);
        }
    }
    while let Some(m) = queue.pop_front() {
        let (area, d) = reached[&m];
        let mut links = maps.get(&m).cloned().unwrap_or_default();
        if Some(m) == start {
            links.extend(auto.iter().copied());
        }
        for t in targets(&links) {
            if known_set.contains(&t) && !reached.contains_key(&t) {
                reached.insert(t, (area, d + 1));
                found.push(t);
                queue.push_back(t);
            }
        }
    }
    let mut order: Vec<Placed> = found.iter().map(|&id| Placed { id, area: Some(reached[&id].0), depth: reached[&id].1 }).collect();
    // Stable: within an area, the order maps were reached.
    order.sort_by_key(|p| p.area);
    let mut rest: Vec<u32> = known.iter().copied().filter(|id| !reached.contains_key(id)).collect();
    rest.sort_unstable();
    rest.dedup();
    order.extend(rest.into_iter().map(|id| Placed { id, area: None, depth: 0 }));
    order
}

/// Works out the progression order off the UI thread from the raw map
/// and common event files.
pub fn compute(
    start: Option<u32>,
    map_files: Vec<(u32, Vec<u8>)>,
    commons_file: Option<Vec<u8>>,
    known: Vec<u32>,
) -> Vec<Placed> {
    let maps: HashMap<u32, Vec<Link>> = map_files
        .into_iter()
        .filter_map(|(id, bytes)| Some((id, map_links(&rgx_formats::marshal::load(&bytes).ok()?))))
        .collect();
    let commons = commons_file
        .and_then(|b| rgx_formats::marshal::load(&b).ok())
        .map(|v| common_events(&v))
        .unwrap_or_default();
    progression(start, &maps, &commons, &known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Link::{Call, Transfer};

    #[test]
    fn search_matches_id_and_both_names() {
        assert!(matches("", 4, "森", "Forest"));
        assert!(matches("  ", 4, "森", "Forest"));
        assert!(matches("004", 4, "森", "Forest"));
        assert!(matches("4", 4, "森", "Forest"));
        assert!(matches("12", 112, "", ""));
        assert!(!matches("5", 4, "森", "Forest"));
        assert!(matches("森", 4, "森", "Forest"));
        assert!(matches("forEST", 4, "森", "Forest"));
        assert!(matches(" rest ", 4, "森", "Forest"));
        assert!(!matches("castle", 4, "森", "Forest"));
    }

    fn row(depth: usize) -> TreeRow {
        TreeRow { index: 0, depth, has_children: false }
    }

    #[test]
    fn search_keeps_ancestors_only() {
        // 0
        //   1
        //     2
        //   3
        // 4
        //   5
        let tree = [row(0), row(1), row(2), row(1), row(0), row(1)];
        let keep = keep_with_ancestors(&tree, &[false, false, true, false, false, false]);
        assert_eq!(keep, [true, true, true, false, false, false]);
        let keep = keep_with_ancestors(&tree, &[false, false, false, true, false, true]);
        assert_eq!(keep, [true, false, false, true, true, true]);
        assert_eq!(keep_with_ancestors(&tree, &[false; 6]), [false; 6]);
    }

    #[test]
    fn progression_is_breadth_first_in_event_order() {
        let maps: HashMap<u32, Vec<Link>> = [
            (1, vec![Transfer(3), Transfer(2), Call(1)]),
            (2, vec![Transfer(1), Transfer(5)]),
            (3, vec![Transfer(4), Transfer(99)]), // 99: no such map
            (6, vec![Transfer(1)]),               // nothing leads to 6
            (8, vec![Call(2)]),
        ]
        .into_iter()
        .collect();
        let commons = vec![
            // Called from map 1; calls 3 which leads to 7.
            CommonEvent { id: 1, automatic: false, links: vec![Call(3)] },
            CommonEvent { id: 2, automatic: false, links: vec![Transfer(9)] },
            CommonEvent { id: 3, automatic: false, links: vec![Transfer(7), Call(1)] },
            // Autorun: as if on the start map, after its own events.
            CommonEvent { id: 4, automatic: true, links: vec![Transfer(8)] },
        ];
        let known = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        let got = progression(Some(1), &maps, &commons, &known);
        assert_eq!(
            flat(&got),
            vec![
                (1, Some(0), 0),
                (3, Some(0), 1),
                (2, Some(0), 1),
                (7, Some(0), 1),
                (8, Some(0), 1),
                (4, Some(0), 2),
                (5, Some(0), 2),
                (9, Some(0), 2),
                (6, None, 0),
                (10, None, 0),
            ]
        );
        // No start map: everything by id.
        let got = progression(None, &maps, &commons, &[3, 1, 2]);
        assert_eq!(flat(&got), vec![(1, None, 0), (2, None, 0), (3, None, 0)]);
    }

    fn flat(order: &[Placed]) -> Vec<(u32, Option<usize>, usize)> {
        order.iter().map(|p| (p.id, p.area, p.depth)).collect()
    }

    #[test]
    fn hub_destinations_start_areas_in_menu_order() {
        // 1 start -> 2 (the hub town), whose event opens the travel menu.
        // Areas: 30 -> 31 -> 32, 20 -> 21, 40 (also reached from 21).
        let maps: HashMap<u32, Vec<Link>> = [
            (1, vec![Transfer(2)]),
            (2, vec![Call(9), Transfer(1)]),
            (20, vec![Transfer(21), Transfer(33), Call(9)]),
            (21, vec![Transfer(40)]),
            (30, vec![Transfer(31)]),
            // 33 is nearer to 20 than to 30, so it belongs to 20's area.
            (31, vec![Transfer(32), Transfer(33), Call(9)]),
        ]
        .into_iter()
        .collect();
        let travel = CommonEvent {
            id: 9,
            automatic: false,
            // Back to town first (already reached), then the areas in menu order.
            links: vec![Transfer(2), Transfer(30), Transfer(30), Transfer(20), Transfer(40), Transfer(99)],
        };
        let known = [1, 2, 20, 21, 30, 31, 32, 33, 40, 50];
        // Four different targets: not a hub, so it is a way forward from map 2.
        let few = CommonEvent { links: travel.links[..5].to_vec(), ..travel.clone() };
        let got = progression(Some(1), &maps, &[few], &known);
        assert_eq!(flat(&got)[..5], [(1, Some(0), 0), (2, Some(0), 1), (30, Some(0), 2), (20, Some(0), 2), (40, Some(0), 2)]);
        // Five: a hub. Each destination starts its own area, in menu order,
        // the town too; 40 is a destination as well as 21's neighbour.
        let got = progression(Some(1), &maps, &[travel], &known);
        assert_eq!(
            flat(&got),
            vec![
                (1, Some(0), 0),
                (2, Some(1), 0),
                (30, Some(2), 0),
                (31, Some(2), 1),
                (32, Some(2), 2),
                (20, Some(3), 0),
                (21, Some(3), 1),
                (33, Some(3), 1),
                (40, Some(4), 0),
                (50, None, 0),
            ]
        );
    }

    fn obj(class: &str, ivars: Vec<(&str, Value)>) -> Value {
        Value::Object { class: class.into(), ivars: ivars.into_iter().map(|(k, v)| (k.into(), v)).collect() }
    }

    fn cmd(code: i64, params: Vec<i64>) -> Value {
        obj(
            "RPG::EventCommand",
            vec![("@code", Value::Int(code)), ("@parameters", Value::Array(params.into_iter().map(Value::Int).collect()))],
        )
    }

    #[test]
    fn links_come_from_event_pages_and_common_events() {
        let page = |cmds: Vec<Value>| obj("RPG::Event::Page", vec![("@list", Value::Array(cmds))]);
        let event = |pages: Vec<Value>| obj("RPG::Event", vec![("@pages", Value::Array(pages))]);
        let map = obj(
            "RPG::Map",
            vec![(
                "@events",
                Value::Hash(vec![
                    (Value::Int(2), event(vec![page(vec![cmd(201, vec![0, 30, 1, 1, 2, 0])])])),
                    (
                        Value::Int(1),
                        event(vec![
                            page(vec![cmd(101, vec![]), cmd(201, vec![1, 5, 6, 7, 0, 0]), cmd(117, vec![4])]),
                            page(vec![cmd(201, vec![0, 12, 0, 0, 0, 0]), cmd(0, vec![])]),
                        ]),
                    ),
                ]),
            )],
        );
        assert_eq!(map_links(&map), vec![Call(4), Transfer(12), Transfer(30)]);
        let commons = Value::Array(vec![
            Value::Nil,
            obj("RPG::CommonEvent", vec![("@id", Value::Int(1)), ("@trigger", Value::Int(0)), ("@list", Value::Array(vec![cmd(201, vec![0, 3, 0, 0, 0, 0])]))]),
            obj("RPG::CommonEvent", vec![("@id", Value::Int(2)), ("@trigger", Value::Int(2)), ("@list", Value::Array(vec![]))]),
        ]);
        let got = common_events(&commons);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], CommonEvent { id: 1, automatic: false, links: vec![Transfer(3)] });
        assert!(got[1].automatic);
    }
}
