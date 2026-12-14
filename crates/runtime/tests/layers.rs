//! Extra tile layers in the running game, through the headless runner.
//!
//! Needs the game in `<workspace>/game` and a GPU, so it is ignored by
//! default: `cargo test -p rgx-runtime --test layers -- --ignored`.
//! It adds a throwaway mod with a layers file for the map a new game starts
//! on, and removes it again.

use std::path::{Path, PathBuf};
use std::process::Command;

const MAP: u32 = 97;
const W: usize = 28;
const H: usize = 24;
/// A tileset other than the map's own, with an impassable B tile (1) and a
/// passable A5 tile (1537).
const TILESET: u32 = 4;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// A layers file (format version 1) with `tiles` as (x, y, z, id).
fn layers_file(tiles: &[(usize, usize, usize, i16)]) -> Vec<u8> {
    let mut grid = vec![0i16; W * H * 3];
    for &(x, y, z, id) in tiles {
        grid[x + W * (y + H * z)] = id;
    }
    let name = b"test";
    let mut b = b"RGXLAYER".to_vec();
    for v in [1u32, W as u32, H as u32, 1, TILESET, name.len() as u32] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(name);
    for v in grid {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

/// Runs the game to frame 560 and returns its log; screenshot at 420,
/// before the player moves.
fn run(shot: &Path) -> String {
    // Frame 400: stand at (10, 18), open floor on both sides. Then try to
    // step right (onto the impassable extra tile) and left (onto the
    // passable one).
    let eval = "400:$game_message.clear; $game_player.moveto(10,18); [$game_map.check_passage(11,18,15), $game_map.check_passage(9,18,15)];;\
                430:$game_player.move_straight(6); 0;;470:[:right, $game_player.x];;\
                471:$game_player.move_straight(4); 0;;510:[:left, $game_player.x];;\
                511:$game_player.move_straight(6); 0;;550:[:back, $game_player.x]";
    let out = Command::new(env!("CARGO_BIN_EXE_rgx-run"))
        .current_dir(workspace())
        .env("RGX_EVAL", eval)
        .args(["game", "--frames", "560", "--autoplay", "30-300", "--shot"])
        .arg(format!("420={}", shot.display()))
        .output()
        .expect("rgx-run starts");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

#[test]
#[ignore]
fn extra_layers_draw_and_block() {
    let root = workspace();
    let tmp = std::env::temp_dir().join(format!("rgx-layers-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (plain, layered) = (tmp.join("plain.png"), tmp.join("layered.png"));

    let base = run(&plain);
    assert!(base.contains("eval@400: [true, true]"), "both sides open without layers:\n{base}");
    assert!(base.contains("eval@470: [:right, 11]"), "{base}");

    let dir = root.join("mods").join(format!("zz-layers-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Data")).unwrap();
    std::fs::write(dir.join(format!("Data/Map{MAP:03}.layers")), layers_file(&[(11, 18, 2, 1), (9, 18, 0, 1537)])).unwrap();
    let log = run(&layered);
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(log.contains("Data/Map097.layers: 1 extra layer(s)"), "{log}");
    assert!(log.contains("eval@400: [false, true]"), "the extra B tile blocks, the A5 tile does not:\n{log}");
    assert!(log.contains("eval@470: [:right, 10]"), "stepping onto the blocking tile fails:\n{log}");
    assert!(log.contains("eval@510: [:left, 9]"), "stepping onto the passable tile works:\n{log}");
    assert!(log.contains("eval@550: [:back, 10]"), "{log}");

    // The tiles are drawn: the two screenshots differ, and only around them
    // (the player stands at the same place in both).
    let a = image::open(&plain).unwrap().to_rgba8();
    let b = image::open(&layered).unwrap().to_rgba8();
    assert_eq!(a.dimensions(), b.dimensions());
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in a.enumerate_pixels() {
        if p != b.get_pixel(x, y) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    assert!(x0 <= x1, "the extra layer is not visible");
    // Two tiles with the player's cell between them: 3 x 1 tiles.
    assert!(x1 - x0 < 96 && y1 - y0 < 32, "changes spread over ({x0},{y0})-({x1},{y1})");
    let _ = std::fs::remove_dir_all(&tmp);
}
