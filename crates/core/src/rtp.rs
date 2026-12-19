//! The RPG Maker VX Ace run-time package (RTP): the stock graphics and
//! sounds (title screens, battle backs, sound effects...) that games can use
//! without shipping them. RPG Maker's own Game.exe finds them in the
//! system-wide install; a game exported without "include RTP data" crashes
//! on the first one it asks for when there is none.
//!
//! The RTP is mounted under the game, so the game's own files always win.
//! It is looked for, in order:
//! - the folder named by `rtp_dir` in `rgx.toml`,
//! - an `rtp` folder in the home folder (`crate::home::dir`),
//! - where the RTP installer puts it: `Common Files\Enterbrain\RGSS3\
//!   RPGVXAce`, on Windows, or inside the Wine prefix elsewhere.

use crate::home;
use std::path::{Path, PathBuf};

/// The `rgx.toml` key naming the RTP folder.
pub const SETTING: &str = "rtp_dir";

/// The folder an `rtp` copied beside the program goes in.
pub const HOME_FOLDER: &str = "rtp";

/// Where the installer puts it, under a `Common Files` folder.
const INSTALL_SUBDIR: [&str; 3] = ["Enterbrain", "RGSS3", "RPGVXAce"];

/// Folders the RTP fills, which a game that relies on it lacks.
const STOCK: [&str; 3] = ["Graphics/Titles1", "Graphics/Titles2", "Audio/SE"];

/// Whether `dir` looks like the RTP: `Graphics` and `Audio` folders.
pub fn is_rtp(dir: &Path) -> bool {
    dir.join("Graphics").is_dir() && dir.join("Audio").is_dir()
}

/// Every folder the RTP is looked for in, best first, whether it exists or
/// not.
pub fn candidates(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = home::remembered(home, SETTING).into_iter().collect();
    out.push(home.join(HOME_FOLDER));
    let installed = |common: PathBuf| INSTALL_SUBDIR.iter().fold(common, |p, s| p.join(s));
    if cfg!(windows) {
        for var in ["CommonProgramFiles(x86)", "CommonProgramFiles", "CommonProgramW6432"] {
            if let Some(dir) = std::env::var_os(var) {
                out.push(installed(PathBuf::from(dir)));
            }
        }
        out.push(installed(PathBuf::from(r"C:\Program Files (x86)\Common Files")));
        out.push(installed(PathBuf::from(r"C:\Program Files\Common Files")));
    } else {
        let prefixes = std::env::var_os("WINEPREFIX")
            .map(PathBuf::from)
            .into_iter()
            .chain(std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".wine")));
        for prefix in prefixes {
            for program_files in ["Program Files (x86)", "Program Files"] {
                out.push(installed(prefix.join("drive_c").join(program_files).join("Common Files")));
            }
        }
    }
    out.dedup();
    out
}

/// The RTP folder, if there is one.
pub fn find(home: &Path) -> Option<PathBuf> {
    candidates(home).into_iter().find(|d| is_rtp(d))
}

/// Whether the game in `game` lacks the stock files, so it needs the RTP to
/// run. A game that ships them has them loose (RPG Maker never packs them
/// into `Game.rgss3a`), so its folder is enough to tell.
pub fn needed(game: &Path) -> bool {
    !STOCK.iter().all(|sub| has_files(&game.join(sub)))
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut rd| rd.any(|e| e.is_ok_and(|e| e.path().is_file())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rgx-rtp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: PathBuf) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn setting_then_home_folder() {
        let home = scratch("find");
        let local = home.join(HOME_FOLDER);
        std::fs::create_dir_all(local.join("Graphics")).unwrap();
        std::fs::create_dir_all(local.join("Audio")).unwrap();
        assert_eq!(find(&home), Some(local.clone()));

        let chosen = scratch("find-chosen");
        std::fs::create_dir_all(chosen.join("Graphics")).unwrap();
        home::remember(&home, SETTING, &chosen).unwrap();
        // Not an RTP yet (no Audio), so the home folder still wins.
        assert_eq!(find(&home), Some(local));
        std::fs::create_dir_all(chosen.join("Audio")).unwrap();
        assert_eq!(find(&home), Some(chosen.clone()));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&chosen);
    }

    #[test]
    fn needed_until_stock_files_are_loose() {
        let game = scratch("needed");
        assert!(needed(&game));
        touch(game.join("Graphics/Titles1/Castle.png"));
        touch(game.join("Graphics/Titles2/Mist.png"));
        assert!(needed(&game));
        touch(game.join("Audio/SE/Bell1.ogg"));
        assert!(!needed(&game));
        let _ = std::fs::remove_dir_all(&game);
    }
}
