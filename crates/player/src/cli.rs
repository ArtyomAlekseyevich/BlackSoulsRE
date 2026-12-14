//! Command-line options, which override the settings file for one run.

use crate::settings::{parse_text_scale, Settings, TextScale};
use std::path::PathBuf;

pub const USAGE: &str = "\
usage: rgx-player [game-dir] [options]

  game-dir            the game's folder (default: ./game, the player's own
                      folder, or the one remembered in rgx.toml; asked for
                      on first start when none is found)
  --fullscreen        start fullscreen
  --windowed          start in a window
  --scale N           text and window-contents detail, 1 to 4, or 0 / auto
  --mute              no sound
  --no-interpolation  show the game's frames without motion smoothing
  --help              this text

Settings are read from rgx.toml in the working directory if it holds one
(or game/, mods/ or saves/), else beside the player; it is created with
defaults if missing. Options given here apply to this run only.";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Cli {
    pub game_dir: Option<PathBuf>,
    pub fullscreen: Option<bool>,
    pub scale: Option<TextScale>,
    pub mute: bool,
    pub no_interpolation: bool,
    pub help: bool,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => cli.help = true,
            "--fullscreen" => cli.fullscreen = Some(true),
            "--windowed" => cli.fullscreen = Some(false),
            "--mute" => cli.mute = true,
            "--no-interpolation" => cli.no_interpolation = true,
            "--scale" => {
                let value = args.next().ok_or("--scale needs a value: 1 to 4, or auto")?;
                cli.scale = Some(scale_arg(&value)?);
            }
            _ if arg.starts_with("--scale=") => cli.scale = Some(scale_arg(&arg["--scale=".len()..])?),
            _ if arg.starts_with('-') && arg.len() > 1 => return Err(format!("unknown option {arg}")),
            _ if cli.game_dir.is_none() => cli.game_dir = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected argument {arg}")),
        }
    }
    Ok(cli)
}

fn scale_arg(value: &str) -> Result<TextScale, String> {
    parse_text_scale(value).ok_or_else(|| format!("--scale {value}: expected 1 to 4, or auto"))
}

/// Which settings the command line set for this run; these are not
/// written back to the file.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Overridden {
    pub fullscreen: bool,
    pub interpolation: bool,
    pub text_scale: bool,
    pub mute: bool,
}

/// The settings for this run: the file's, with the command line on top.
pub fn apply(file: &Settings, cli: &Cli) -> (Settings, Overridden) {
    let mut s = file.clone();
    let mut o = Overridden::default();
    if let Some(f) = cli.fullscreen {
        s.fullscreen = f;
        o.fullscreen = true;
    }
    if let Some(scale) = cli.scale {
        s.text_scale = scale;
        o.text_scale = true;
    }
    if cli.mute {
        s.mute = true;
        o.mute = true;
    }
    if cli.no_interpolation {
        s.interpolation = false;
        o.interpolation = true;
    }
    (s, o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;

    fn args(list: &[&str]) -> Result<Cli, String> {
        parse(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_arguments() {
        assert_eq!(args(&[]).unwrap(), Cli::default());
    }

    #[test]
    fn all_options() {
        let cli = args(&["mygame", "--fullscreen", "--scale", "3", "--mute", "--no-interpolation"]).unwrap();
        assert_eq!(cli.game_dir, Some(PathBuf::from("mygame")));
        assert_eq!(cli.fullscreen, Some(true));
        assert_eq!(cli.scale, Some(TextScale::Fixed(3)));
        assert!(cli.mute && cli.no_interpolation && !cli.help);
    }

    #[test]
    fn last_window_mode_wins_and_scale_forms() {
        assert_eq!(args(&["--fullscreen", "--windowed"]).unwrap().fullscreen, Some(false));
        assert_eq!(args(&["--scale=auto"]).unwrap().scale, Some(TextScale::Auto));
        assert_eq!(args(&["--scale", "0"]).unwrap().scale, Some(TextScale::Auto));
        assert!(args(&["--help"]).unwrap().help);
    }

    #[test]
    fn bad_arguments() {
        assert!(args(&["--scale"]).is_err());
        assert!(args(&["--scale", "7"]).is_err());
        assert!(args(&["--frobnicate"]).is_err());
        assert!(args(&["a", "b"]).is_err());
    }

    #[test]
    fn command_line_beats_the_file() {
        let file = settings::parse(
            "fullscreen = true\ninterpolation = true\ntext_scale = 2\nmute = false\nscaling = \"integer\"",
        )
        .settings;
        let cli = args(&["--windowed", "--scale", "4", "--mute", "--no-interpolation"]).unwrap();
        let (s, o) = apply(&file, &cli);
        assert!(!s.fullscreen && !s.interpolation && s.mute);
        assert_eq!(s.text_scale, TextScale::Fixed(4));
        assert_eq!(s.scaling, file.scaling, "untouched settings come from the file");
        assert_eq!(o, Overridden { fullscreen: true, interpolation: true, text_scale: true, mute: true });
    }

    #[test]
    fn nothing_overridden_without_options() {
        let file = Settings::default();
        let (s, o) = apply(&file, &Cli::default());
        assert_eq!(s, file);
        assert_eq!(o, Overridden::default());
    }
}
