//! Runs an RGSS3 game's own scripts on an embedded Ruby, with the engine
//! supplying the built-in classes the scripts expect.
//!
//! The scripts own the main loop: they call `Graphics.update` once per frame,
//! and that call lands in [`Host::end_frame`].

use flate2::read::ZlibDecoder;
use magnus::prelude::*;
use magnus::{function, RArray, RModule, RString, Ruby, Value};
use rgx_gfx::Frame;

mod draw;
mod light;
pub mod path;
mod sound;
use rgx_core::vfs::{ArchiveSource, Context, DirSource, Vfs};
use rgx_formats::archive::Archive;
use rgx_formats::marshal;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Mouse buttons, as bits of [`Mouse::held`] and [`Mouse::pressed`].
pub mod mouse_button {
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const MIDDLE: u8 = 4;
    /// The "back" side button.
    pub const BACK: u8 = 8;
    pub const FORWARD: u8 = 16;
}

/// The mouse as the game sees it, read once per frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mouse {
    /// Position in the game's logical screen pixels (after scaling and
    /// widescreen), clamped to the screen.
    pub x: f32,
    pub y: f32,
    /// The cursor is over the game's screen (not off the window or on a bar).
    pub inside: bool,
    /// Buttons held now ([`mouse_button`] bits).
    pub held: u8,
    /// Buttons that went down since the last read, even if already released.
    pub pressed: u8,
    /// Wheel notches since the last read; positive is away from the player (up).
    pub wheel: i32,
    /// The cursor moved since the last read.
    pub moved: bool,
}

/// What drives the game from outside: frame pacing and input.
pub trait Host: Send {
    /// Receives a finished frame. With `wait`, returns once the frame's time
    /// has passed. Return false to stop the game.
    fn present(&mut self, frame: Frame, wait: bool) -> bool;
    /// Renders a frame without showing it: straight RGBA at its logical size.
    fn snapshot(&mut self, frame: Frame) -> Vec<u8>;
    /// Whether a button (`"C"`, `"DOWN"`, ...) is held this frame.
    fn pressed(&mut self, _button: &str) -> bool {
        false
    }
    /// The mouse since the last call, or None when mouse input is off.
    fn mouse(&mut self) -> Option<Mouse> {
        None
    }
    /// True once when the player asked to restart the game (F12).
    fn reset_requested(&mut self) -> bool {
        false
    }
    fn log(&mut self, line: &str) {
        eprintln!("{line}");
    }
}

pub struct Config {
    pub game_dir: PathBuf,
    /// The RPG Maker VX Ace RTP, mounted under the game (`rgx_core::rtp`).
    pub rtp_dir: Option<PathBuf>,
    /// Subfolders are mounted as mods, in name order.
    pub mods_dir: PathBuf,
    /// Becomes the working directory, so saves stay out of the game folder.
    pub save_dir: PathBuf,
    /// Verify the RPG class definitions against the game's data, then stop.
    pub check_data: bool,
    /// Run without opening an audio device.
    pub mute: bool,
    /// How many times finer than the game's own pixels script-drawn bitmaps
    /// (text, gauges, window contents) are kept. 1 is the original.
    pub scale: u32,
    /// Width over height of the display to fill by widening the game's
    /// screen, or None to keep the shape the game asks for.
    pub aspect: Option<f64>,
}

static VFS: OnceLock<Vfs> = OnceLock::new();
static HOST: Mutex<Option<Box<dyn Host>>> = Mutex::new(None);

pub(crate) const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp"];

pub(crate) fn with_host<T>(f: impl FnOnce(&mut dyn Host) -> T) -> T {
    let mut guard = HOST.lock().unwrap();
    f(guard.as_mut().expect("host is set before scripts run").as_mut())
}

pub(crate) fn vfs() -> &'static Vfs {
    VFS.get().expect("file system is mounted before scripts run")
}

pub fn mount(game_dir: &Path, rtp_dir: Option<&Path>, mods_dir: &Path) -> Result<Vfs, String> {
    let mut vfs = Vfs::new();
    // Lowest: the stock files, for a game exported without them.
    if let Some(rtp) = rtp_dir {
        vfs.mount(Box::new(DirSource::new("rtp", rtp)));
    }
    let rd = std::fs::read_dir(game_dir).map_err(|e| format!("{}: {e}", game_dir.display()))?;
    let archive = rd
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rgss3a")));
    if let Some(path) = archive {
        let archive = Archive::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        vfs.mount(Box::new(ArchiveSource::new("archive", archive)));
    }
    vfs.mount(Box::new(DirSource::new("game", game_dir)));
    // Mods switched off in rgx.toml (`disabled_mods`) are left out.
    for m in rgx_core::mods::active(mods_dir) {
        vfs.mount(Box::new(DirSource::new(format!("mod:{}", m.name), m.dir)));
    }
    Ok(vfs)
}

/// Decodes the script file into `(name, source)` pairs.
pub fn load_scripts(vfs: &Vfs) -> Result<Vec<(String, String)>, String> {
    let found = vfs
        .resolve("Data/Scripts.rvdata2", &[], Context::default())
        .ok_or("the game has no Data/Scripts.rvdata2")?;
    let data = vfs.read(&found).map_err(|e| e.to_string())?;
    let root = marshal::load(&data).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for item in root.as_array().ok_or("script file is not an array")? {
        let fields = item.as_array().unwrap_or(&[]);
        let (Some(name), Some(packed)) = (
            fields.get(1).and_then(marshal::Value::as_bytes),
            fields.get(2).and_then(marshal::Value::as_bytes),
        ) else {
            continue;
        };
        let mut raw = Vec::new();
        ZlibDecoder::new(packed).read_to_end(&mut raw).map_err(|e| e.to_string())?;
        out.push((
            String::from_utf8_lossy(name).into_owned(),
            String::from_utf8_lossy(&raw).into_owned(),
        ));
    }
    Ok(out)
}

fn rb_read_file(ruby: &Ruby, path: String) -> Option<RString> {
    let found = vfs().resolve(&path, &[], Context::default())?;
    vfs().read(&found).ok().map(|bytes| ruby.str_from_slice(&bytes))
}

fn rb_list(prefix: String) -> Vec<String> {
    let prefix = prefix.to_lowercase();
    vfs()
        .entries()
        .into_iter()
        .map(|(path, _)| path)
        .filter(|p| p.to_lowercase().starts_with(&prefix))
        .collect()
}

fn rb_pressed(button: String) -> bool {
    with_host(|h| h.pressed(&button))
}

/// `[x, y, inside, held, pressed, wheel, moved]`, or nil with mouse input off.
fn rb_mouse() -> Option<(f64, f64, bool, u8, u8, i32, bool)> {
    with_host(|h| h.mouse()).map(|m| (m.x as f64, m.y as f64, m.inside, m.held, m.pressed, m.wheel, m.moved))
}

fn rb_reset_requested() -> bool {
    with_host(|h| h.reset_requested())
}

fn rb_log(line: String) {
    with_host(|h| h.log(&line));
}

fn err(e: magnus::Error) -> String {
    e.to_string()
}

/// Runs the game until it exits or the host stops it.
/// Ruby can be started once per process, so this can be called once.
/// The folder a packaged build keeps Ruby's encoding libraries in, beside
/// the program (see `scripts/package.sh`).
pub const BUNDLED_RUBY_DIR: &str = "ruby";

/// Points Ruby at the libraries packed beside the program, when there are
/// some: a downloaded build carries its own Ruby, whose built-in paths lead
/// nowhere on the player's machine. Without them even `Encoding::UTF_8` is
/// missing. Call first thing in `main`, before any other thread starts.
pub fn use_bundled_ruby() {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(BUNDLED_RUBY_DIR))) else {
        return;
    };
    if dir.join("enc").is_dir() {
        // Safe while the program is still single-threaded, as documented.
        std::env::set_var("RUBYLIB", &dir);
        // No standard library is packed, so don't go looking for gems.
        std::env::set_var("RUBYOPT", "--disable-gems");
    }
}

pub fn run(config: Config, host: Box<dyn Host>) -> Result<(), String> {
    let result = run_inner(config, host);
    // Dropping the host tells whoever is on the other end that the game is over.
    *HOST.lock().unwrap() = None;
    result
}

fn run_inner(config: Config, host: Box<dyn Host>) -> Result<(), String> {
    let mounted = mount(&config.game_dir, config.rtp_dir.as_deref(), &config.mods_dir)?;
    let scripts = load_scripts(&mounted)?;
    VFS.set(mounted).map_err(|_| "the runtime can only be started once")?;
    *HOST.lock().unwrap() = Some(host);

    std::fs::create_dir_all(&config.save_dir).map_err(|e| e.to_string())?;
    std::env::set_current_dir(&config.save_dir).map_err(|e| e.to_string())?;

    let ruby = unsafe { magnus::embed::init() };
    let rgx: RModule = ruby.define_module("RGX").map_err(err)?;
    rgx.define_singleton_method("read_file", function!(rb_read_file, 1)).map_err(err)?;
    rgx.define_singleton_method("list", function!(rb_list, 1)).map_err(err)?;
    rgx.define_singleton_method("pressed", function!(rb_pressed, 1)).map_err(err)?;
    rgx.define_singleton_method("log", function!(rb_log, 1)).map_err(err)?;
    rgx.define_singleton_method("reset_requested", function!(rb_reset_requested, 0)).map_err(err)?;
    rgx.define_singleton_method("mouse", function!(rb_mouse, 0)).map_err(err)?;
    path::define(&ruby, rgx).map_err(err)?;
    draw::set_scale(config.scale.max(1));
    draw::define(&ruby, rgx).map_err(err)?;
    sound::define(&ruby, rgx).map_err(err)?;
    light::define(&ruby, rgx).map_err(err)?;
    draw::load_fonts();
    sound::start(config.mute);

    for (name, source) in [
        ("compat.rb", include_str!("prelude/compat.rb")),
        ("rgss.rb", include_str!("prelude/rgss.rb")),
        ("rpg.rb", include_str!("prelude/rpg.rb")),
        ("translate.rb", include_str!("prelude/translate.rb")),
        ("wide.rb", include_str!("prelude/wide.rb")),
        ("layers.rb", include_str!("prelude/layers.rb")),
        ("light.rb", include_str!("prelude/light.rb")),
        ("testkit.rb", include_str!("prelude/testkit.rb")),
        ("mouse.rb", include_str!("prelude/mouse.rb")),
        ("title.rb", include_str!("prelude/title.rb")),
        ("battle.rb", include_str!("prelude/battle.rb")),
        ("movement.rb", include_str!("prelude/movement.rb")),
    ] {
        ruby.eval::<Value>(source).map_err(|e| format!("engine prelude {name}: {e}"))?;
    }

    if let Some(aspect) = config.aspect.filter(|a| a.is_finite() && *a > 0.0) {
        // At most 32:9; beyond that the view is wider than most maps.
        ruby.eval::<Value>(&format!("Graphics.rgx_aspect = {:.6}", aspect.min(32.0 / 9.0))).map_err(err)?;
    }

    if config.check_data {
        let lines: Vec<String> = rgx.funcall("check_data", ()).map_err(err)?;
        for line in lines {
            with_host(|h| h.log(&line));
        }
        return Ok(());
    }

    let list: RArray = ruby.ary_new();
    for (name, source) in &scripts {
        list.push((name.as_str(), source.as_str())).map_err(err)?;
    }
    let translation: RModule = ruby.eval("RGX::Translation").map_err(err)?;
    translation.funcall::<_, _, Value>("load", ()).map_err(err)?;
    // RGX_EXPORT_STRINGS=/absolute/file.tsv writes the strings that still
    // need translating and stops, instead of running the game.
    // RGX_EXPORT_EDITOR_STRINGS does the same for the names an editor shows.
    if let Ok(path) = std::env::var("RGX_EXPORT_EDITOR_STRINGS") {
        translation.funcall::<_, _, Value>("export_editor", (path,)).map_err(err)?;
        return Ok(());
    }
    if let Ok(path) = std::env::var("RGX_EXPORT_STRINGS") {
        translation.funcall::<_, _, Value>("export", (path, list)).map_err(err)?;
        return Ok(());
    }
    let report: Option<String> = rgx.funcall("run_all", (list,)).map_err(err)?;
    match report {
        None => Ok(()),
        Some(report) => Err(report),
    }
}
