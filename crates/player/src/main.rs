// A release build on Windows opens no console window beside the game.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! The game window. The game's scripts run on a logic thread at their own
//! fixed rate and hand finished frames to this thread, which draws them at
//! the display's rate and resolution.
//!
//! Usage: rgx-player [game-dir] [options]     (see `--help`)
//!
//! Settings live in `rgx.toml` (see `rgx_core::home`). Engine keys: F1
//! lists bindings, F2 frame rates in the title, F3 testing kit (on the map),
//! F4 interpolation, F10
//! scaling mode, F11 or Alt+Enter fullscreen, F12 restart. The mouse works
//! in menus and on the map (`mouse = false` turns it off); the OS cursor
//! hides while it rests or the keyboard or a gamepad is in use.

mod cli;
mod display;
mod gamepad;
mod input;
mod mouse;
mod settings;
mod timing;

use cli::Overridden;
use display::{choose_present_mode, initial_window_size, text_scale, window_title};
use gamepad::Gamepads;
use input::{merged_bits, KeyTable, BUTTONS, HOTKEYS, MOUSE_HELP, PAD_HELP};
use rgx_core::home;
use rgx_core::screen::{fit, Fit};
use rgx_gfx::scene::{interpolate, Cmd};
use rgx_gfx::{Frame, Renderer};
use rgx_runtime::{Config, Host, Mouse};
use settings::{fit_name, Change, Settings, TextScale};
use std::collections::HashSet;
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use timing::{blend_alpha, blend_duration, next_deadline, wait_until, RateCounter};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

const CRASH_LOG: &str = "rgx-crash.log";

/// Set by SIGTERM / SIGINT; the window thread notices and quits cleanly.
static TERMINATE: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
fn install_signal_handlers() {
    extern "C" fn on_signal(_: libc::c_int) {
        // Only an atomic store: safe inside a signal handler.
        TERMINATE.store(true, Ordering::Relaxed);
    }
    let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only performs an atomic store.
    unsafe {
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
}

#[cfg(not(unix))]
fn install_signal_handlers() {}

struct Shared {
    buttons: AtomicU32,
    quit: AtomicBool,
    reset: AtomicBool,
    /// Keys held right now, for the engine's own tools that read raw keys
    /// (`RGX.pressed("key:F3")`) rather than game buttons.
    keys: Mutex<HashSet<KeyCode>>,
    /// None with `mouse = false`.
    mouse: Option<Mutex<mouse::Tracker>>,
}

impl Shared {
    fn new(mouse: bool) -> Shared {
        Shared {
            buttons: AtomicU32::new(0),
            quit: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            keys: Mutex::new(HashSet::new()),
            mouse: mouse.then(|| Mutex::new(mouse::Tracker::default())),
        }
    }

    fn with_mouse(&self, f: impl FnOnce(&mut mouse::Tracker)) {
        if let Some(Ok(mut m)) = self.mouse.as_ref().map(|m| m.lock()) {
            f(&mut m);
        }
    }
}

enum Msg {
    Frame(Frame),
    Snapshot(Frame, Sender<Vec<u8>>),
    Log(String),
    /// The scripts have finished; the error report if they stopped on one.
    Finished(Option<String>),
}

/// The logic thread's side of the window.
struct WindowHost {
    tx: Sender<Msg>,
    shared: Arc<Shared>,
    next_tick: Instant,
}

impl Host for WindowHost {
    fn present(&mut self, frame: Frame, wait: bool) -> bool {
        let rate = frame.rate.max(1);
        if self.tx.send(Msg::Frame(frame)).is_err() {
            return false;
        }
        if wait {
            let period = Duration::from_secs_f64(1.0 / rate as f64);
            self.next_tick = next_deadline(self.next_tick, Instant::now(), period);
            wait_until(self.next_tick);
        }
        !self.shared.quit.load(Ordering::Relaxed)
    }

    fn snapshot(&mut self, frame: Frame) -> Vec<u8> {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Msg::Snapshot(frame, tx)).is_err() {
            return Vec::new();
        }
        rx.recv().unwrap_or_default()
    }

    fn pressed(&mut self, button: &str) -> bool {
        if let Some(name) = button.strip_prefix("key:") {
            return input::key_from_name(name)
                .is_some_and(|k| self.shared.keys.lock().is_ok_and(|keys| keys.contains(&k)));
        }
        let bits = self.shared.buttons.load(Ordering::Relaxed);
        BUTTONS.iter().position(|b| *b == button).is_some_and(|i| bits & (1 << i) != 0)
    }

    fn reset_requested(&mut self) -> bool {
        self.shared.reset.swap(false, Ordering::AcqRel)
    }

    fn mouse(&mut self) -> Option<Mouse> {
        self.shared.mouse.as_ref()?.lock().ok().map(|mut m| m.take())
    }

    fn log(&mut self, line: &str) {
        let _ = self.tx.send(Msg::Log(line.to_string()));
    }
}

/// Where `rgx-crash.log` goes, set once the home folder is known.
static CRASH_LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// One crash-log entry; `kind` is "script error", "startup error"...
fn crash_entry(timestamp: &str, kind: &str, report: &str) -> String {
    format!("[{timestamp}] {kind}:\n{}\n\n", report.trim_end())
}

fn write_crash_log(path: &Path, kind: &str, report: &str) {
    let entry = crash_entry(&timing::now_timestamp(), kind, report);
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(entry.as_bytes()));
    match written {
        Ok(()) => eprintln!("(written to {})", path.display()),
        Err(e) => eprintln!("could not write {}: {e}", path.display()),
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

/// Everything needed to start the scripts once the window exists.
struct LogicStart {
    game_dir: PathBuf,
    cwd: PathBuf,
    mute: bool,
    widescreen: bool,
    text_scale: TextScale,
    host: Box<WindowHost>,
    done: Sender<Msg>,
}

impl LogicStart {
    fn spawn(self, window_width: u32, window_height: u32) -> std::io::Result<()> {
        let scale = text_scale(self.text_scale, window_height);
        let config = Config {
            game_dir: self.game_dir,
            rtp_dir: rgx_core::rtp::find(&self.cwd),
            mods_dir: self.cwd.join("mods"),
            save_dir: self.cwd.join("saves"),
            check_data: false,
            mute: self.mute,
            scale,
            aspect: (self.widescreen && window_height > 0).then(|| window_width as f64 / window_height as f64),
        };
        // The runtime changes the working directory, so fix the path now.
        let crash_log = self.cwd.join(CRASH_LOG);
        let (host, done) = (self.host, self.done);
        std::thread::Builder::new().name("logic".into()).spawn(move || {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rgx_runtime::run(config, host)));
            let report = match run {
                Ok(Ok(())) => None,
                Ok(Err(report)) => Some(report),
                Err(payload) => Some(format!("engine panic: {}", panic_text(payload.as_ref()))),
            };
            if let Some(report) = &report {
                eprintln!("script error:\n{report}");
                write_crash_log(&crash_log, "script error", report);
            }
            let _ = done.send(Msg::Finished(report));
        })?;
        Ok(())
    }
}

struct Gfx {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// The surface format without gamma conversion, so colours pass through
    /// exactly as the game blended them.
    view_format: wgpu::TextureFormat,
    renderer: Renderer,
}

impl Gfx {
    fn new(window: Arc<Window>, vsync: bool) -> Result<Self, Box<dyn Error>> {
        // Each step is logged before it runs: if a driver crashes in one, the
        // log's last line says which.
        eprintln!("graphics: looking for an adapter");
        let instance = rgx_gfx::render::instance();
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .ok_or("no graphics adapter can draw to this window")?;
        eprintln!("graphics: opening {}", rgx_gfx::render::adapter_name(&adapter));
        let (device, queue) =
            pollster::block_on(adapter.request_device(&rgx_gfx::render::device_descriptor(&adapter), None))
                .map_err(|e| format!("{}: {e}", rgx_gfx::render::adapter_name(&adapter)))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface is not supported by the adapter")?;
        let caps = surface.get_capabilities(&adapter);
        config.present_mode = choose_present_mode(vsync, &caps.present_modes);
        let can_view = adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
        let (format, view_format) = surface_formats(config.format, &caps.formats, can_view);
        config.format = format;
        if view_format != format {
            config.view_formats.push(view_format);
        }
        surface.configure(&device, &config);
        let info = adapter.get_info();
        let limits = adapter.limits();
        eprintln!("display: {}, {:?}", rgx_gfx::render::adapter_name(&adapter), config.present_mode);
        eprintln!(
            "gpu: {:?}, driver {} {}, max texture {}, compute {}, surface {:?}",
            info.device_type,
            info.driver,
            info.driver_info,
            limits.max_texture_dimension_2d,
            if limits.max_compute_workgroups_per_dimension > 0 { "yes" } else { "no" },
            config.format
        );
        let renderer = Renderer::new(device, queue);
        eprintln!("graphics: ready");
        Ok(Gfx { surface, config, view_format, renderer })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 && (width, height) != (self.config.width, self.config.height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(self.renderer.device(), &self.config);
        }
    }
}

/// The surface's format and the one it is drawn through. Colours must reach
/// the screen exactly as the game blended them, with no gamma conversion,
/// so an sRGB surface is drawn through its plain twin when the adapter can
/// view it that way, and otherwise a plain format is used outright.
fn surface_formats(
    preferred: wgpu::TextureFormat,
    supported: &[wgpu::TextureFormat],
    can_view: bool,
) -> (wgpu::TextureFormat, wgpu::TextureFormat) {
    let plain = preferred.remove_srgb_suffix();
    if plain == preferred || can_view {
        return (preferred, plain);
    }
    match supported.iter().copied().find(|f| !f.is_srgb()) {
        Some(f) => (f, f),
        // Only sRGB on offer: colours come out a little light, but it runs.
        None => (preferred, preferred),
    }
}

/// What draining the logic thread's messages found.
enum Drained {
    Running,
    /// The scripts are done; the exit status to leave with.
    Finished(i32),
}

struct App {
    title: String,
    settings: Settings,
    keys: KeyTable,
    /// Declared before the window so it is dropped first: the graphics
    /// driver still talks to the window system while shutting down.
    gfx: Option<Gfx>,
    window: Option<Arc<Window>>,
    rx: Receiver<Msg>,
    shared: Arc<Shared>,
    start: Option<LogicStart>,
    mods: ModifiersState,
    held: HashSet<KeyCode>,
    pads: Gamepads,
    pad_bits: u32,
    cursor: mouse::CursorShow,
    focused: bool,
    /// Window is minimised, hidden or zero-sized: nothing to draw.
    hidden: bool,
    size: (u32, u32),
    min_size: (u32, u32),
    prev: Option<Frame>,
    curr: Option<Frame>,
    curr_at: Instant,
    /// How long the blend from `prev` to `curr` takes, in seconds.
    blend_secs: f32,
    blended: Vec<Cmd>,
    last_service: Instant,
    display_rate: RateCounter,
    logic_rate: RateCounter,
    exit_code: i32,
    /// Why starting failed, shown in a box after the event loop ends.
    fatal: Option<String>,
}

impl App {
    /// Gives up starting: writes the crash log and keeps `text` to show once
    /// the window is gone.
    fn fail(&mut self, text: &str) {
        eprintln!("{text}");
        if let Some(path) = CRASH_LOG_PATH.get() {
            write_crash_log(path, "startup error", text);
        }
        self.exit_code = 1;
        self.fatal = Some(text.to_string());
    }

    fn toggle_fullscreen(&mut self) {
        if let Some(w) = &self.window {
            let next = match w.fullscreen() {
                Some(_) => None,
                None => Some(Fullscreen::Borderless(None)),
            };
            self.settings.fullscreen = next.is_some();
            w.set_fullscreen(next);
        }
    }

    fn sync_buttons(&self) {
        let bits = if self.focused { self.keys.held_bits(&self.held) | self.pad_bits } else { 0 };
        self.shared.buttons.store(bits, Ordering::Relaxed);
        if let Ok(mut keys) = self.shared.keys.lock() {
            keys.clear();
            if self.focused {
                keys.extend(self.held.iter().copied());
            }
        }
    }

    fn poll_pads(&mut self) {
        let pads = self.pads.poll();
        let bits = merged_bits(0, pads);
        if bits != self.pad_bits {
            if bits & !self.pad_bits != 0 {
                self.hide_cursor_for_other_input();
            }
            self.pad_bits = bits;
            self.sync_buttons();
        }
    }

    fn set_cursor_visible(&self, change: Option<bool>) {
        if let (Some(visible), Some(w)) = (change, &self.window) {
            w.set_cursor_visible(visible);
        }
    }

    fn hide_cursor_for_other_input(&mut self) {
        let change = self.cursor.other_input();
        self.set_cursor_visible(change);
    }

    /// Where the game's screen is in the window right now.
    fn mouse_layout(&self) -> mouse::Layout {
        let logical = self
            .curr
            .as_ref()
            .filter(|f| f.width > 0 && f.height > 0)
            .map_or(rgx_core::screen::LOGICAL, |f| (f.width, f.height));
        let window = self.gfx.as_ref().map_or(self.size, |g| (g.config.width, g.config.height));
        mouse::Layout { logical, window, mode: self.settings.scaling }
    }

    fn relayout_mouse(&self) {
        let layout = self.mouse_layout();
        self.shared.with_mouse(|m| m.relayout(layout));
    }

    fn print_info(&self) {
        eprintln!("{}", bindings_text(&self.keys));
        let s = &self.settings;
        eprintln!(
            "settings: fullscreen {}, scaling {}, interpolation {}, vsync {}, text_scale {}, \
             window {}, mute {}, fps_overlay {}, mouse {}, wasd {}",
            s.fullscreen,
            fit_name(s.scaling),
            s.interpolation,
            s.vsync,
            match s.text_scale {
                TextScale::Auto => "auto".to_string(),
                TextScale::Fixed(n) => n.to_string(),
            },
            match s.window_size {
                Some((w, h)) => format!("{w}x{h}"),
                None => "auto".to_string(),
            },
            s.mute,
            s.fps_overlay,
            s.mouse,
            s.wasd
        );
        if let Some(g) = &self.gfx {
            eprintln!(
                "window {}x{}, present mode {:?}",
                g.config.width, g.config.height, g.config.present_mode
            );
        }
    }

    fn refresh_title(&self, readout: Option<(f32, f32)>) {
        if let Some(w) = &self.window {
            w.set_title(&window_title(&self.title, readout, self.settings.interpolation, self.settings.scaling));
        }
    }

    /// Engine keys. Returns true when the key was one.
    fn hotkey(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::F11 => self.toggle_fullscreen(),
            KeyCode::Enter if self.mods.alt_key() => self.toggle_fullscreen(),
            KeyCode::F4 => {
                self.settings.interpolation = !self.settings.interpolation;
                eprintln!("interpolation {}", if self.settings.interpolation { "on" } else { "off" });
            }
            KeyCode::F10 => {
                self.settings.scaling = match self.settings.scaling {
                    Fit::Letterbox => Fit::Integer,
                    Fit::Integer => Fit::Stretch,
                    Fit::Stretch => Fit::Letterbox,
                };
                eprintln!("scaling {}", fit_name(self.settings.scaling));
                self.relayout_mouse();
            }
            KeyCode::F2 => {
                self.settings.fps_overlay = !self.settings.fps_overlay;
                let now = Instant::now();
                self.display_rate = RateCounter::new(now, self.display_rate.window);
                self.logic_rate = RateCounter::new(now, self.logic_rate.window);
                self.refresh_title(None);
            }
            KeyCode::F1 => self.print_info(),
            KeyCode::F12 => {
                eprintln!("restarting the game");
                self.shared.reset.store(true, Ordering::Release);
            }
            _ => return false,
        }
        true
    }

    fn key(&mut self, code: KeyCode, pressed: bool) {
        if pressed {
            self.hide_cursor_for_other_input();
            if self.hotkey(code) {
                return;
            }
            self.held.insert(code);
        } else {
            self.held.remove(&code);
        }
        self.sync_buttons();
    }

    fn take_frame(&mut self, frame: Frame) {
        self.logic_rate.tick();
        let Some(g) = &mut self.gfx else { return };
        g.renderer.apply(&frame);
        if frame.capture_freeze {
            let size = scene_size(&frame, &g.config, self.settings.scaling);
            g.renderer.draw(&frame, &frame.cmds, size);
            g.renderer.freeze();
        }
        if (frame.width, frame.height) != self.min_size && frame.width > 0 && frame.height > 0 {
            self.min_size = (frame.width, frame.height);
            if let Some(w) = &self.window {
                w.set_min_inner_size(Some(PhysicalSize::new(frame.width, frame.height)));
            }
        }
        let now = Instant::now();
        let measured = self.curr.as_ref().map(|_| (now - self.curr_at).as_secs_f32());
        self.blend_secs = blend_duration(measured, frame.rate);
        let resized = self.curr.as_ref().is_none_or(|c| (c.width, c.height) != (frame.width, frame.height));
        self.prev = self.curr.take();
        self.curr = Some(frame);
        self.curr_at = now;
        if resized {
            self.relayout_mouse();
        }
    }

    /// Takes everything the logic thread sent.
    fn drain(&mut self) -> Drained {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Frame(frame)) => self.take_frame(frame),
                Ok(Msg::Snapshot(frame, reply)) => {
                    let pixels = match &mut self.gfx {
                        Some(g) => {
                            g.renderer.apply(&frame);
                            g.renderer.snapshot(&frame, &frame.cmds)
                        }
                        None => Vec::new(),
                    };
                    let _ = reply.send(pixels);
                }
                Ok(Msg::Log(line)) => eprintln!("{line}"),
                Ok(Msg::Finished(None)) => return Drained::Finished(0),
                Ok(Msg::Finished(Some(report))) => {
                    // Already in the crash log; say so instead of just closing.
                    let first = report.lines().find(|l| !l.trim().is_empty()).unwrap_or("unknown error").trim();
                    self.fatal = Some(format!(
                        "The game stopped with an error:\n\n{first}\n\nThe details are in {CRASH_LOG} beside the player. To send them in, use Report a problem in the launcher."
                    ));
                    return Drained::Finished(1);
                }
                Err(mpsc::TryRecvError::Empty) => return Drained::Running,
                // Only before the scripts start, when nothing holds a sender.
                Err(mpsc::TryRecvError::Disconnected) => return Drained::Finished(self.exit_code),
            }
        }
    }

    /// Input and logic messages; done every redraw, or on a timer while
    /// nothing is being drawn.
    fn service(&mut self, event_loop: &ActiveEventLoop) {
        self.last_service = Instant::now();
        self.poll_pads();
        if let Drained::Finished(code) = self.drain() {
            self.exit_code = code;
            event_loop.exit();
        }
    }

    fn redraw(&mut self) {
        if self.hidden {
            return;
        }
        let (Some(g), Some(curr)) = (&mut self.gfx, &self.curr) else { return };
        let surface = match g.surface.get_current_texture() {
            Ok(s) => s,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                g.surface.configure(g.renderer.device(), &g.config);
                return;
            }
            Err(e) => {
                eprintln!("skipped frame: {e}");
                return;
            }
        };
        let rect = fit((curr.width, curr.height), (g.config.width, g.config.height), self.settings.scaling);
        let size = (rect.w.round() as u32, rect.h.round() as u32);

        // Blend from the previous tick towards the newest one. This shows
        // motion one tick late but at the display's full rate.
        let alpha = blend_alpha(self.curr_at.elapsed().as_secs_f32(), self.blend_secs);
        let blend_from = self.prev.as_ref().filter(|p| {
            self.settings.interpolation && p.width == curr.width && p.height == curr.height && curr.mix.is_none()
        });
        match blend_from {
            Some(prev) => {
                interpolate(&prev.cmds, &curr.cmds, alpha, &mut self.blended);
                g.renderer.draw(curr, &self.blended, size);
            }
            None => g.renderer.draw(curr, &curr.cmds, size),
        }

        let view = surface.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(g.view_format),
            ..Default::default()
        });
        g.renderer.composite(&view, g.view_format, [rect.x, rect.y, rect.w, rect.h], curr.mix, curr.brightness);
        surface.present();
        self.display_rate.tick();
    }

    fn update_readout(&mut self) {
        if !self.settings.fps_overlay {
            return;
        }
        let now = Instant::now();
        if let Some(fps) = self.display_rate.sample(now) {
            let logic = self.logic_rate.sample(now).unwrap_or(0.0);
            self.refresh_title(Some((fps, logic)));
        }
    }

    fn update_hidden(&mut self) {
        let minimised = self.window.as_ref().and_then(|w| w.is_minimized()).unwrap_or(false);
        self.hidden = minimised || self.size.0 == 0 || self.size.1 == 0;
    }
}

fn scene_size(frame: &Frame, config: &wgpu::SurfaceConfiguration, mode: Fit) -> (u32, u32) {
    let rect = fit((frame.width, frame.height), (config.width, config.height), mode);
    (rect.w.round() as u32, rect.h.round() as u32)
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let monitor = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next());
        let monitor_size = monitor.as_ref().map(|m| (m.size().width, m.size().height));
        let (w, h) = self.settings.window_size.unwrap_or_else(|| initial_window_size(monitor_size));
        let mut attrs = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_min_inner_size(PhysicalSize::new(self.min_size.0, self.min_size.1));
        if self.settings.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.fail(&format!("Could not create the game window: {e}"));
                return event_loop.exit();
            }
        };
        match Gfx::new(window.clone(), self.settings.vsync) {
            Ok(g) => self.gfx = Some(g),
            Err(e) => {
                self.fail(&format!(
                    "Could not start the renderer: {e}\n\nUpdating the graphics driver may help. To try another graphics API, set the environment variable WGPU_BACKEND to dx12, vulkan or gl.\n\nTo send this in, use Report a problem in the launcher."
                ));
                return event_loop.exit();
            }
        }
        let inner = window.inner_size();
        self.size = (inner.width, inner.height);
        self.window = Some(window);
        if self.settings.fps_overlay {
            self.refresh_title(Some((0.0, 0.0)));
        }

        // Pick the text detail from the size the game will actually show at.
        let (width, height) = match (self.settings.fullscreen, monitor_size) {
            (true, Some(size)) => size,
            _ if inner.height > 0 => (inner.width, inner.height),
            _ => (w, h),
        };
        if let Some(start) = self.start.take() {
            if let Err(e) = start.spawn(width, height) {
                tell_user(&format!("Could not start the game: {e}"));
                self.exit_code = 1;
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.shared.quit.store(true, Ordering::Relaxed);
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                self.size = (size.width, size.height);
                if let Some(g) = &mut self.gfx {
                    g.resize(size.width, size.height);
                }
                self.update_hidden();
                self.relayout_mouse();
            }
            WindowEvent::Occluded(occluded) => {
                if occluded {
                    self.hidden = true;
                } else {
                    self.update_hidden();
                }
            }
            WindowEvent::Focused(focused) => {
                // Keys released while unfocused would otherwise stay held;
                // gamepads are ignored until focus returns.
                self.focused = focused;
                self.held.clear();
                self.sync_buttons();
                self.shared.with_mouse(|m| m.release_all());
            }
            WindowEvent::CursorMoved { position, .. } => {
                let layout = self.mouse_layout();
                let mut moved = false;
                self.shared.with_mouse(|m| moved = m.moved_to((position.x, position.y), layout));
                // Without mouse input the cursor still shows when moved.
                if moved || self.shared.mouse.is_none() {
                    let change = self.cursor.mouse_moved(Instant::now());
                    self.set_cursor_visible(change);
                }
            }
            WindowEvent::CursorLeft { .. } => self.shared.with_mouse(|m| m.left_window()),
            WindowEvent::MouseInput { state, button, .. } => {
                let bit = mouse::button_bit(button);
                let down = state == ElementState::Pressed && self.focused;
                self.shared.with_mouse(|m| m.button(bit, down));
                if down {
                    let change = self.cursor.mouse_moved(Instant::now());
                    self.set_cursor_visible(change);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.focused {
                    let n = mouse::notches(delta);
                    self.shared.with_mouse(|m| m.scroll(n));
                }
                let change = self.cursor.mouse_moved(Instant::now());
                self.set_cursor_visible(change);
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let (PhysicalKey::Code(code), false) = (event.physical_key, event.repeat) {
                    self.key(code, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::RedrawRequested => {
                self.service(event_loop);
                self.redraw();
                self.update_readout();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if TERMINATE.load(Ordering::Relaxed) {
            self.shared.quit.store(true, Ordering::Relaxed);
            return event_loop.exit();
        }
        // While nothing is drawn (minimised, or the compositor withholds
        // redraws) keep taking the logic thread's frames on a timer, since
        // it may be waiting on a snapshot.
        if self.last_service.elapsed() >= Duration::from_millis(10) {
            self.service(event_loop);
        }
        let change = self.cursor.tick(Instant::now());
        self.set_cursor_visible(change);
        if !self.hidden {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10)));
    }
}

/// Key bindings for `--help` and F1.
fn bindings_text(keys: &KeyTable) -> String {
    let mut out = String::from("engine keys:\n");
    for (key, what) in HOTKEYS {
        out += &format!("  {key:<16} {what}\n");
    }
    out += "game buttons (keyboard):\n";
    for line in keys.describe() {
        out += &format!("  {line}\n");
    }
    out += "mouse:\n";
    for (what, does) in MOUSE_HELP {
        out += &format!("  {what:<16} {does}\n");
    }
    out += &format!("gamepad: {PAD_HELP}");
    out
}

/// The run-time changes that go back into the settings file: those made
/// with hotkeys, except settings the command line set for this run.
fn write_back(file: &Settings, overridden: Overridden, now: &Settings) -> Vec<Change> {
    let mut changes = Vec::new();
    if !overridden.fullscreen && now.fullscreen != file.fullscreen {
        changes.push(Change::Bool("fullscreen", now.fullscreen));
    }
    if now.scaling != file.scaling {
        changes.push(Change::Text("scaling", fit_name(now.scaling)));
    }
    if !overridden.interpolation && now.interpolation != file.interpolation {
        changes.push(Change::Bool("interpolation", now.interpolation));
    }
    changes
}

/// The window title the game declares in its `Game.ini`.
fn game_title(game_dir: &Path) -> String {
    let ini = std::fs::read(game_dir.join("Game.ini")).unwrap_or_default();
    String::from_utf8_lossy(&ini)
        .lines()
        .find_map(|l| l.trim().strip_prefix("Title=").map(|t| t.trim().to_string()))
        .unwrap_or_else(|| "rgx player".to_string())
}

/// What a bug report needs to know about where things are and how the player
/// is set up.
fn log_setup(home: &Path, game_dir: &Path, settings: &Settings) {
    let version = std::fs::read_to_string(game_dir.join("ver.txt")).unwrap_or_default();
    let version = version.lines().next().unwrap_or("").trim();
    eprintln!("game: {} ({}){}", game_dir.display(), game_title(game_dir), if version.is_empty() { String::new() } else { format!(", version {version}") });
    let archive = game_dir.join("Game.rgss3a").is_file();
    eprintln!("game files: archive {}, needs RTP {}", if archive { "yes" } else { "no" }, if rgx_core::rtp::needed(game_dir) { "yes" } else { "no" });
    match rgx_core::rtp::find(home) {
        Some(dir) => eprintln!("rtp: {}", dir.display()),
        None => eprintln!("rtp: not found"),
    }
    let mods: Vec<String> = rgx_core::mods::list(&home.join("mods"))
        .into_iter()
        .map(|m| if m.enabled { m.name } else { format!("{} (off)", m.name) })
        .collect();
    eprintln!("mods: {}", if mods.is_empty() { "none".to_string() } else { mods.join(", ") });
    eprintln!(
        "settings: fullscreen {}, scaling {:?}, vsync {}, widescreen {}, text scale {:?}, interpolation {}, mute {}",
        settings.fullscreen, settings.scaling, settings.vsync, settings.widescreen, settings.text_scale, settings.interpolation, settings.mute
    );
}

/// Shown on the console and, for a player started without one, in a box.
fn tell_user(text: &str) {
    eprintln!("{text}");
    if cfg!(windows) || std::env::var_os("TERM").is_none() {
        rfd::MessageDialog::new()
            .set_title("Black Souls RE")
            .set_description(text)
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}

/// First start with no game found: asks for the game's folder and remembers
/// it in the settings file. None when the player should quit.
fn pick_game(home: &Path) -> Option<PathBuf> {
    eprintln!("no game folder found; asking for one");
    let mut start = home.to_path_buf();
    loop {
        let picked = rfd::FileDialog::new()
            .set_title("Choose your Black Souls folder (the one with Game.exe)")
            .set_directory(&start)
            .pick_folder()?;
        if home::is_game(&picked) {
            if let Err(e) = home::remember_game(home, &picked) {
                eprintln!("could not remember the game folder: {e}");
            }
            return Some(picked);
        }
        let again = rfd::MessageDialog::new()
            .set_title("Black Souls RE")
            .set_description(format!(
                "{} doesn't look like the game's folder.\n\nChoose the folder that holds Game.exe and Game.ini.",
                picked.display()
            ))
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show();
        if again != rfd::MessageDialogResult::Ok {
            return None;
        }
        start = picked;
    }
}

fn run() -> i32 {
    let cli = match cli::parse(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("{e}\n\n{}", cli::USAGE);
            return 2;
        }
    };
    // Settings, mods and saves live here; see `rgx_core::home`.
    let cwd = home::dir();
    let _ = CRASH_LOG_PATH.set(cwd.join(CRASH_LOG));
    // A driver that crashes takes the process down without a panic.
    rgx_core::nativecrash::log_to(&cwd.join(CRASH_LOG));
    let settings_path = cwd.join(settings::FILE_NAME);
    if cli.help {
        let loaded = settings::load_or_create(&settings_path, false);
        let (keys, _) = KeyTable::build(&loaded.settings.keys, loaded.settings.wasd);
        println!("{}\n\n{}", cli::USAGE, bindings_text(&keys));
        return 0;
    }
    // Everything printed from here on also goes to rgx-player.log.
    rgx_core::sessionlog::start(&cwd, "rgx-player");
    eprintln!("home: {}", cwd.display());

    let loaded = settings::load_or_create(&settings_path, true);
    for w in &loaded.warnings {
        eprintln!("warning: {w}");
    }
    let (settings, overridden) = cli::apply(&loaded.settings, &cli);
    let (keys, key_warnings) = KeyTable::build(&settings.keys, settings.wasd);
    for w in &key_warnings {
        eprintln!("warning: {w}");
    }

    let game_dir = match &cli.game_dir {
        Some(dir) => std::env::current_dir().unwrap_or_default().join(dir),
        None => match home::find_game(&cwd).or_else(|| pick_game(&cwd)) {
            Some(dir) => dir,
            None => return 1,
        },
    };
    if !game_dir.is_dir() {
        tell_user(&format!("Game folder not found: {}", game_dir.display()));
        return 1;
    }
    log_setup(&cwd, &game_dir, &settings);
    install_signal_handlers();

    let shared = Arc::new(Shared::new(settings.mouse));
    let (tx, rx) = mpsc::channel();
    let host = Box::new(WindowHost { tx: tx.clone(), shared: shared.clone(), next_tick: Instant::now() });
    let start = LogicStart {
        game_dir: game_dir.clone(),
        cwd: cwd.clone(),
        mute: settings.mute,
        widescreen: settings.widescreen,
        text_scale: settings.text_scale,
        host,
        done: tx,
    };

    let event_loop = match EventLoop::new() {
        Ok(l) => l,
        Err(e) => {
            tell_user(&format!("Could not open a window: {e}"));
            return 1;
        }
    };
    let now = Instant::now();
    let half_second = Duration::from_millis(500);
    let mut app = App {
        title: game_title(&game_dir),
        settings,
        keys,
        gfx: None,
        window: None,
        rx,
        shared,
        start: Some(start),
        mods: ModifiersState::empty(),
        held: HashSet::new(),
        pads: Gamepads::new(),
        pad_bits: 0,
        cursor: mouse::CursorShow::new(now),
        focused: true,
        hidden: false,
        size: (1, 1),
        min_size: (rgx_core::screen::LOGICAL.0, rgx_core::screen::LOGICAL.1),
        prev: None,
        curr: None,
        curr_at: now,
        blend_secs: timing::tick_secs(60),
        blended: Vec::new(),
        last_service: now,
        display_rate: RateCounter::new(now, half_second),
        logic_rate: RateCounter::new(now, half_second),
        exit_code: 0,
        fatal: None,
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("window error: {e}");
        app.exit_code = 1;
    }

    if let Some(w) = &app.window {
        app.settings.fullscreen = w.fullscreen().is_some();
    }
    let changes = write_back(&loaded.settings, overridden, &app.settings);
    if !changes.is_empty() {
        if loaded.writable {
            if let Err(e) = settings::save_changes(&settings_path, &changes) {
                eprintln!("could not save {}: {e}", settings_path.display());
            }
        } else {
            eprintln!("{} could not be read, so this session's changes were not saved", settings::FILE_NAME);
        }
    }
    // Graphics before the window, for the same reason as the field order.
    app.gfx = None;
    app.window = None;
    if let Some(text) = &app.fatal {
        tell_user(text);
    }
    app.exit_code
}

fn main() {
    rgx_runtime::use_bundled_ruby();
    // A panic on this thread (the window and renderer) goes in the crash log
    // too; the logic thread logs its own.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() == Some("main") {
            if let Some(path) = CRASH_LOG_PATH.get() {
                write_crash_log(path, "engine panic", &format!("{info}\n{}", std::backtrace::Backtrace::force_capture()));
            }
        }
        default_hook(info);
    }));
    let code = match std::panic::catch_unwind(run) {
        Ok(code) => code,
        Err(payload) => {
            rgx_core::sessionlog::finish();
            tell_user(&format!(
                "Black Souls RE stopped: {}\n\nThe details are in {CRASH_LOG}. To send them in, use Report a problem in the launcher.",
                panic_text(payload.as_ref())
            ));
            101
        }
    };
    eprintln!("player exiting with code {code}");
    rgx_core::sessionlog::finish();
    // The logic thread may be mid-frame; leaving now is the clean way out.
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_back_only_hotkey_changes_not_overrides() {
        let file = Settings::default();
        let mut now = file.clone();
        assert!(write_back(&file, Overridden::default(), &now).is_empty());

        now.fullscreen = true;
        now.scaling = Fit::Integer;
        now.interpolation = false;
        now.mute = true; // never written back
        assert_eq!(
            write_back(&file, Overridden::default(), &now),
            vec![
                Change::Bool("fullscreen", true),
                Change::Text("scaling", "integer"),
                Change::Bool("interpolation", false),
            ]
        );

        // --fullscreen and --no-interpolation are for this run only.
        let o = Overridden { fullscreen: true, interpolation: true, ..Default::default() };
        assert_eq!(write_back(&file, o, &now), vec![Change::Text("scaling", "integer")]);
    }

    #[test]
    fn command_line_values_are_not_saved() {
        let file = settings::parse("fullscreen = false").settings;
        let c = cli::parse(["--fullscreen".to_string(), "--no-interpolation".to_string()]).unwrap();
        let (now, o) = cli::apply(&file, &c);
        assert!(write_back(&file, o, &now).is_empty());
    }

    #[test]
    fn surface_formats_avoid_gamma_conversion() {
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
        // Viewing an sRGB surface as plain works on most adapters.
        assert_eq!(surface_formats(Bgra8UnormSrgb, &[Bgra8UnormSrgb, Bgra8Unorm], true), (Bgra8UnormSrgb, Bgra8Unorm));
        // Without that, a plain format is used outright.
        assert_eq!(surface_formats(Rgba8UnormSrgb, &[Rgba8UnormSrgb, Rgba8Unorm], false), (Rgba8Unorm, Rgba8Unorm));
        assert_eq!(surface_formats(Bgra8Unorm, &[Bgra8Unorm], false), (Bgra8Unorm, Bgra8Unorm));
        assert_eq!(surface_formats(Rgba8UnormSrgb, &[Rgba8UnormSrgb], false), (Rgba8UnormSrgb, Rgba8UnormSrgb));
    }

    #[test]
    fn crash_entries() {
        let e = crash_entry("2026-01-02 03:04:05 UTC", "script error", "NoMethodError\n  at Scene_Map\n");
        assert_eq!(e, "[2026-01-02 03:04:05 UTC] script error:\nNoMethodError\n  at Scene_Map\n\n");
    }

    #[test]
    fn crash_log_appends() {
        let dir = std::env::temp_dir().join(format!("rgx-player-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(CRASH_LOG);
        let _ = std::fs::remove_file(&path);
        write_crash_log(&path, "script error", "first");
        write_crash_log(&path, "script error", "second");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("first") && text.contains("second"));
        assert_eq!(text.matches("script error").count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn panic_payloads() {
        let a: Box<dyn std::any::Any + Send> = Box::new("boom");
        let b: Box<dyn std::any::Any + Send> = Box::new(String::from("bang"));
        assert_eq!(panic_text(a.as_ref()), "boom");
        assert_eq!(panic_text(b.as_ref()), "bang");
    }

    #[test]
    fn help_lists_every_button_and_hotkey() {
        let (keys, _) = KeyTable::build(&[], true);
        let text = bindings_text(&keys);
        for b in BUTTONS {
            assert!(text.contains(&format!("{b:>5}:")), "{b}");
        }
        assert!(text.contains("F12") && text.contains("restart"));
        assert!(text.contains("KeyZ"));
        assert!(text.contains("KeyW") && text.contains("mouse:") && text.contains("right click"));
    }

    #[test]
    fn reset_is_reported_once() {
        let (tx, _rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            buttons: AtomicU32::new(0),
            quit: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            keys: Mutex::new(HashSet::new()),
            mouse: None,
        });
        let mut host = WindowHost { tx, shared: shared.clone(), next_tick: Instant::now() };
        assert!(!host.reset_requested());
        shared.reset.store(true, Ordering::Release);
        assert!(host.reset_requested());
        assert!(!host.reset_requested());
    }

    #[test]
    fn pressed_reads_the_shared_bits() {
        let (tx, _rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            buttons: AtomicU32::new(input::bit("C") | input::bit("LEFT")),
            quit: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            keys: Mutex::new(HashSet::new()),
            mouse: None,
        });
        let mut host = WindowHost { tx, shared, next_tick: Instant::now() };
        assert!(host.pressed("C") && host.pressed("LEFT"));
        assert!(!host.pressed("B") && !host.pressed("bogus"));
    }

    #[test]
    fn pressed_reads_raw_keys() {
        let (tx, _rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            buttons: AtomicU32::new(0),
            quit: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            keys: Mutex::new(HashSet::from([KeyCode::F3, KeyCode::KeyT])),
            mouse: None,
        });
        let mut host = WindowHost { tx, shared, next_tick: Instant::now() };
        assert!(host.pressed("key:F3") && host.pressed("key:KeyT"));
        assert!(!host.pressed("key:KeyA") && !host.pressed("key:bogus") && !host.pressed("F3"));
    }

    #[test]
    fn mouse_reaches_the_game_only_when_on() {
        let (tx, _rx) = mpsc::channel();
        let shared = Arc::new(Shared::new(false));
        let mut host = WindowHost { tx: tx.clone(), shared, next_tick: Instant::now() };
        assert_eq!(host.mouse(), None, "mouse = false");

        let shared = Arc::new(Shared::new(true));
        let mut host = WindowHost { tx, shared: shared.clone(), next_tick: Instant::now() };
        let layout = mouse::Layout { logical: (544, 416), window: (1088, 832), mode: Fit::Stretch };
        shared.with_mouse(|m| {
            m.moved_to((20.0, 40.0), layout);
            m.button(rgx_runtime::mouse_button::LEFT, true);
            m.scroll(-1.0);
        });
        let m = host.mouse().unwrap();
        assert!(m.inside && m.moved && m.wheel == -1);
        assert_eq!((m.x, m.y, m.pressed), (10.0, 20.0, rgx_runtime::mouse_button::LEFT));
        let m = host.mouse().unwrap();
        assert!(!m.moved && m.pressed == 0 && m.held == rgx_runtime::mouse_button::LEFT);
    }
}
