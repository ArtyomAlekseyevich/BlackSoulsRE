//! Tile path finding for click-to-move (prelude `mouse.rb`).
//!
//! A* over a map's tiles with 4-way steps. Whether a step is allowed is the
//! caller's question (the game's own `passable?`), asked lazily and at most
//! once per tile edge, so only the part of the map the search reaches costs
//! anything. Directions use the game's numbering: 2 down, 4 left, 6 right,
//! 8 up.

use magnus::{function, prelude::*, Error, RArray, RModule, Ruby, Value};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// A route from the start: the steps to take, and whether it ends on a goal
/// (false: it ends on the reachable tile closest to one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub dirs: Vec<u8>,
    pub reached: bool,
}

/// The map's shape: size, and whether it loops around in either direction.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub width: i32,
    pub height: i32,
    pub loop_x: bool,
    pub loop_y: bool,
}

impl Grid {
    fn step(&self, (x, y): (i32, i32), d: u8) -> Option<(i32, i32)> {
        let (mut nx, mut ny) = match d {
            2 => (x, y + 1),
            4 => (x - 1, y),
            6 => (x + 1, y),
            _ => (x, y - 1),
        };
        if self.loop_x {
            nx = nx.rem_euclid(self.width.max(1));
        }
        if self.loop_y {
            ny = ny.rem_euclid(self.height.max(1));
        }
        (nx >= 0 && ny >= 0 && nx < self.width && ny < self.height).then_some((nx, ny))
    }

    fn axis_distance(a: i32, b: i32, size: i32, looped: bool) -> i32 {
        let d = (a - b).abs();
        if looped { d.min(size - d) } else { d }
    }

    fn distance(&self, a: (i32, i32), b: (i32, i32)) -> i32 {
        Self::axis_distance(a.0, b.0, self.width, self.loop_x) + Self::axis_distance(a.1, b.1, self.height, self.loop_y)
    }
}

const DIRS: [u8; 4] = [2, 4, 6, 8];

/// Finds the shortest route from `start` to any of `goals`, expanding at
/// most `limit` tiles. `passable(x, y, d)` says whether a step from (x, y)
/// in direction d is allowed. With no route to a goal, the route leads to
/// the explored tile nearest a goal if that is nearer than the start; None
/// when there is nowhere better to go.
pub fn find<E>(
    grid: Grid,
    start: (i32, i32),
    goals: &[(i32, i32)],
    limit: usize,
    mut passable: impl FnMut(i32, i32, u8) -> Result<bool, E>,
) -> Result<Option<Route>, E> {
    let goals: Vec<(i32, i32)> = goals
        .iter()
        .copied()
        .filter(|&(x, y)| x >= 0 && y >= 0 && x < grid.width && y < grid.height)
        .collect();
    if goals.is_empty() {
        return Ok(None);
    }
    let h = |p: (i32, i32)| goals.iter().map(|&g| grid.distance(p, g)).min().unwrap_or(0);
    if goals.contains(&start) {
        return Ok(Some(Route { dirs: Vec::new(), reached: true }));
    }
    // tile -> (cost so far, the tile and direction it was reached from)
    let mut seen: HashMap<(i32, i32), (i32, Option<((i32, i32), u8)>)> = HashMap::new();
    let mut open = BinaryHeap::new();
    let mut seq = 0u32;
    seen.insert(start, (0, None));
    // Ties go to the tile nearer the goal, then to the earlier one, which
    // keeps routes straight rather than zigzagging.
    open.push(Reverse((h(start), h(start), seq, start)));
    let mut best = (h(start), start);
    let mut expanded = 0;
    let mut found = None;
    let mut closed = std::collections::HashSet::new();
    while let Some(Reverse((_, hn, _, at))) = open.pop() {
        if !closed.insert(at) {
            continue;
        }
        let cost = seen[&at].0;
        if goals.contains(&at) {
            found = Some(at);
            break;
        }
        if hn < best.0 {
            best = (hn, at);
        }
        expanded += 1;
        if expanded > limit {
            break;
        }
        for d in DIRS {
            let Some(next) = grid.step(at, d) else { continue };
            let new_cost = cost + 1;
            if closed.contains(&next) || seen.get(&next).is_some_and(|(c, _)| *c <= new_cost) {
                continue;
            }
            if !passable(at.0, at.1, d)? {
                continue;
            }
            seen.insert(next, (new_cost, Some((at, d))));
            seq += 1;
            let hn = h(next);
            open.push(Reverse((new_cost + hn, hn, seq, next)));
        }
    }
    let (end, reached) = match found {
        Some(goal) => (goal, true),
        None if best.1 != start => (best.1, false),
        None => return Ok(None),
    };
    let mut dirs = Vec::new();
    let mut at = end;
    while let Some((_, Some((from, d)))) = seen.get(&at) {
        dirs.push(*d);
        at = *from;
    }
    dirs.reverse();
    Ok(Some(Route { dirs, reached }))
}

/// `RGX.find_path(sx, sy, goals, width, height, loop_x, loop_y, limit, passable)`:
/// `goals` is `[[x, y], ...]` and `passable` a proc called as
/// `passable.call(x, y, d)`. Returns `[reached, [d, ...]]` or nil.
#[allow(clippy::too_many_arguments)]
fn rb_find_path(
    ruby: &Ruby,
    sx: i32,
    sy: i32,
    goals: RArray,
    width: i32,
    height: i32,
    loop_x: bool,
    loop_y: bool,
    limit: usize,
    passable: Value,
) -> Result<Option<RArray>, Error> {
    let goals: Vec<(i32, i32)> = goals.to_vec::<(i32, i32)>()?;
    let grid = Grid { width, height, loop_x, loop_y };
    let route = find(grid, (sx, sy), &goals, limit.min(20_000), |x, y, d| {
        passable.funcall::<_, _, Value>("call", (x, y, d as i32)).map(|v| v.to_bool())
    })?;
    Ok(route.map(|r| {
        let out = ruby.ary_new();
        let _ = out.push(r.reached);
        let _ = out.push(ruby.ary_from_iter(r.dirs.iter().map(|&d| d as i64)));
        out
    }))
}

pub fn define(_ruby: &Ruby, rgx: RModule) -> Result<(), Error> {
    rgx.define_singleton_method("find_path", function!(rb_find_path, 9))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    /// A map drawn as text: `#` is a wall, anything else floor.
    fn grid(rows: &[&str]) -> (Grid, Vec<Vec<bool>>) {
        let walls: Vec<Vec<bool>> = rows.iter().map(|r| r.chars().map(|c| c == '#').collect()).collect();
        (Grid { width: rows[0].len() as i32, height: rows.len() as i32, loop_x: false, loop_y: false }, walls)
    }

    fn run(rows: &[&str], start: (i32, i32), goals: &[(i32, i32)], limit: usize) -> Option<Route> {
        let (g, walls) = grid(rows);
        let r: Result<_, Infallible> = find(g, start, goals, limit, |x, y, d| {
            Ok(match g.step((x, y), d) {
                Some((nx, ny)) => !walls[ny as usize][nx as usize],
                None => false,
            })
        });
        r.unwrap()
    }

    fn walk(start: (i32, i32), dirs: &[u8]) -> (i32, i32) {
        dirs.iter().fold(start, |(x, y), d| match d {
            2 => (x, y + 1),
            4 => (x - 1, y),
            6 => (x + 1, y),
            _ => (x, y - 1),
        })
    }

    #[test]
    fn straight_line() {
        let r = run(&["......"], (0, 0), &[(5, 0)], 100).unwrap();
        assert_eq!(r, Route { dirs: vec![6; 5], reached: true });
    }

    #[test]
    fn already_there() {
        let r = run(&["..."], (1, 0), &[(1, 0)], 100).unwrap();
        assert!(r.reached && r.dirs.is_empty());
    }

    #[test]
    fn around_a_wall() {
        let rows = [
            ".....", //
            ".###.", //
            "..#..", //
            ".....",
        ];
        let r = run(&rows, (1, 2), &[(3, 2)], 100).unwrap();
        assert!(r.reached);
        assert_eq!(walk((1, 2), &r.dirs), (3, 2));
        // Shortest: down, right x2, up = 4 steps.
        assert_eq!(r.dirs.len(), 4, "{:?}", r.dirs);
    }

    #[test]
    fn any_of_several_goals() {
        let r = run(&["........"], (0, 0), &[(7, 0), (2, 0)], 100).unwrap();
        assert_eq!(walk((0, 0), &r.dirs), (2, 0));
    }

    #[test]
    fn unreachable_goes_as_near_as_it_can() {
        let rows = [
            "....#.", //
            "....#.", //
            "....#.",
        ];
        let r = run(&rows, (0, 1), &[(5, 1)], 100).unwrap();
        assert!(!r.reached);
        assert_eq!(walk((0, 1), &r.dirs), (3, 1));
        // Nowhere nearer than where we stand: no route at all.
        assert_eq!(run(&rows, (3, 1), &[(5, 1)], 100), None);
    }

    #[test]
    fn search_limit_stops_early() {
        let row = ".".repeat(200);
        let rows = [row.as_str()];
        let r = run(&rows, (0, 0), &[(199, 0)], 50).unwrap();
        assert!(!r.reached, "the goal is beyond the limit");
        assert!(r.dirs.len() <= 51);
    }

    #[test]
    fn goals_off_the_map_are_ignored() {
        assert_eq!(run(&["..."], (0, 0), &[(9, 9), (-1, 0)], 100), None);
    }

    #[test]
    fn one_way_steps_are_respected() {
        // A ledge: going right from (1,0) is allowed, going left onto it is not.
        let g = Grid { width: 3, height: 1, loop_x: false, loop_y: false };
        let pass = |x: i32, _y: i32, d: u8| -> Result<bool, Infallible> { Ok(!(x == 2 && d == 4)) };
        assert!(find(g, (2, 0), &[(0, 0)], 100, pass).unwrap().is_none());
        assert!(find(g, (0, 0), &[(2, 0)], 100, pass).unwrap().unwrap().reached);
    }

    #[test]
    fn looping_maps_wrap_around() {
        let g = Grid { width: 10, height: 1, loop_x: true, loop_y: false };
        let r = find(g, (1, 0), &[(8, 0)], 100, |_, _, _| Ok::<_, Infallible>(true)).unwrap().unwrap();
        assert_eq!(r.dirs, vec![4, 4, 4], "across the seam is shorter");
    }

    #[test]
    fn errors_from_the_question_stop_the_search() {
        let g = Grid { width: 3, height: 1, loop_x: false, loop_y: false };
        let r = find(g, (0, 0), &[(2, 0)], 100, |_, _, _| Err::<bool, _>("boom"));
        assert_eq!(r, Err("boom"));
    }

    #[test]
    fn each_edge_is_asked_about_once() {
        let g = Grid { width: 8, height: 8, loop_x: false, loop_y: false };
        let mut asked = std::collections::HashSet::new();
        let r = find(g, (0, 0), &[(7, 7)], 1000, |x, y, d| {
            assert!(asked.insert((x, y, d)), "asked twice about {x},{y},{d}");
            Ok::<_, Infallible>(true)
        });
        assert_eq!(r.unwrap().unwrap().dirs.len(), 14);
    }
}
