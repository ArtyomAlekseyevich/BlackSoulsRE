//! Unpacks your own copy of an RGSS3 game for local study and modding:
//! the archive's files, the script sources, and a report of which engine
//! features the scripts rely on.
//!
//! Usage: rgx-extract <game-dir> <out-dir>

use flate2::read::ZlibDecoder;
use rgx_formats::archive::Archive;
use rgx_formats::marshal::{self, Value};
use std::error::Error;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Engine surface worth counting: each is something the runtime must provide.
const FEATURES: &[&str] = &[
    "Win32API.new",
    "DL::",
    "Fiddle",
    "Graphics.resize_screen",
    "Graphics.frame_rate",
    "Graphics.freeze",
    "Graphics.transition",
    "Graphics.snap_to_bitmap",
    "Graphics.play_movie",
    "Bitmap.new",
    "Sprite.new",
    "Viewport.new",
    "Tilemap.new",
    "Plane.new",
    "Window.new",
    "Font.",
    "Audio.",
    "Input.",
    "load_data",
    "save_data",
    "msgbox",
    "rgss_main",
    "get_pixel",
    "set_pixel",
    "stretch_blt",
    "gradient_fill_rect",
    "blur",
    "radial_blur",
    "hue_change",
    "wave_amp",
    "bush_depth",
    "flash",
];

/// Lines matching these are listed in full, since each needs a decision.
const LISTED: &[&str] = &["Win32API.new", "DL::", "Fiddle", "resize_screen", "frame_rate ="];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: rgx-extract <game-dir> <out-dir>");
        std::process::exit(2);
    }
    if let Err(e) = run(Path::new(&args[0]), Path::new(&args[1])) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// Finds a file in `dir` by name without regard to case.
fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
    })
}

fn run(game: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(out)?;
    let mut scripts: Option<Vec<u8>> = None;

    if let Some(path) = find(game, "Game.rgss3a") {
        let archive = Archive::open(&path)?;
        println!("archive: {} files", archive.entries().len());
        for entry in archive.entries() {
            // Entry names come from the archive, so keep them inside `out`.
            if entry.name.split('/').any(|part| part == ".." || part.is_empty()) {
                eprintln!("skipping suspicious entry name: {}", entry.name);
                continue;
            }
            let data = archive.read(entry)?;
            let dest = out.join(&entry.name);
            std::fs::create_dir_all(dest.parent().unwrap())?;
            std::fs::write(&dest, &data)?;
            if entry.name.eq_ignore_ascii_case("Data/Scripts.rvdata2") {
                scripts = Some(data);
            }
        }
    } else {
        println!("no Game.rgss3a found; looking for loose data files");
    }

    if scripts.is_none() {
        let loose = find(game, "Data").and_then(|d| find(&d, "Scripts.rvdata2"));
        if let Some(p) = loose {
            scripts = Some(std::fs::read(p)?);
        }
    }
    let Some(scripts) = scripts else {
        return Err("no Scripts.rvdata2 in the archive or the Data folder".into());
    };

    let sources = dump_scripts(&scripts, &out.join("Scripts"))?;
    println!("scripts: {} written", sources.len());
    let report = inventory(&sources);
    std::fs::write(out.join("inventory.txt"), &report)?;
    println!("inventory: {}", out.join("inventory.txt").display());
    Ok(())
}

/// The script file is an array of `[id, name, zlib-compressed source]`.
fn dump_scripts(data: &[u8], dir: &Path) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    let root = marshal::load(data)?;
    let list = root.as_array().ok_or("script file is not an array")?;
    let mut out = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let fields = item.as_array().unwrap_or(&[]);
        let (Some(name), Some(packed)) =
            (fields.get(1).and_then(Value::as_bytes), fields.get(2).and_then(Value::as_bytes))
        else {
            eprintln!("script {i}: unexpected shape, skipped");
            continue;
        };
        let mut raw = Vec::new();
        ZlibDecoder::new(packed).read_to_end(&mut raw)?;
        let source = String::from_utf8_lossy(&raw).into_owned();
        let name = String::from_utf8_lossy(name).into_owned();
        let safe: String =
            name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
        std::fs::write(dir.join(format!("{i:03}_{safe}.rb")), &source)?;
        out.push((name, source));
    }
    Ok(out)
}

fn inventory(sources: &[(String, String)]) -> String {
    let mut report = String::from("Engine features used by the scripts\n\n");
    for feature in FEATURES {
        let (mut total, mut files) = (0, 0);
        for (_, src) in sources {
            let n: usize = src
                .lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .map(|l| l.matches(feature).count())
                .sum();
            total += n;
            files += (n > 0) as usize;
        }
        if total > 0 {
            writeln!(report, "{feature:<28} {total:>5} uses in {files:>3} scripts").unwrap();
        }
    }
    report.push_str("\nLines that need a decision\n\n");
    for (name, src) in sources {
        for (n, line) in src.lines().enumerate() {
            let code = line.trim();
            if !code.starts_with('#') && LISTED.iter().any(|p| code.contains(p)) {
                writeln!(report, "{name}:{}: {code}", n + 1).unwrap();
            }
        }
    }
    report
}
