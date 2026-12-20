//! A log of everything a program prints, kept on disk for bug reports.
//!
//! `start` points the process's standard error at a pipe and copies each
//! line into `<name>.log` in the home folder, with the seconds since start,
//! and on to the console when there is one. A release build on Windows has
//! no console, so before this anything printed there was lost; panics, the
//! graphics and audio libraries and the game's own log lines all write to
//! standard error, so they all land in the file. The previous session's
//! log is kept as `<name>.old.log`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Printed by `finish`, so it can tell when everything before it is on disk.
const END_MARK: &str = "\u{1}rgx-log-end";

struct Running {
    path: PathBuf,
    done: Arc<AtomicBool>,
}

static RUNNING: OnceLock<Running> = OnceLock::new();

/// The log file for program `name` ("rgx-player") in `dir`.
pub fn path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.log"))
}

/// The previous session's log.
pub fn old_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.old.log"))
}

/// Starts logging program `name` into `dir`. Returns the log's path, or
/// None when it could not be set up (the program carries on without).
/// Call once, early, before other threads print.
pub fn start(dir: &Path, name: &str) -> Option<PathBuf> {
    if let Some(r) = RUNNING.get() {
        return Some(r.path.clone());
    }
    let path = path(dir, name);
    if path.exists() {
        let _ = std::fs::rename(&path, old_path(dir, name));
    }
    let mut file = std::fs::File::create(&path).ok()?;
    let _ = writeln!(file, "{}", header(name));
    let (reader, writer) = std::io::pipe().ok()?;
    let console = redirect_stderr(writer)?;
    let done = Arc::new(AtomicBool::new(false));
    let seen_end = done.clone();
    let start = Instant::now();
    std::thread::Builder::new()
        .name("session-log".into())
        .spawn(move || {
            let mut console = console;
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                if line == END_MARK {
                    seen_end.store(true, Ordering::Release);
                    continue;
                }
                // Flushed at once: the next thing to happen may be a crash.
                let _ = writeln!(file, "[{:8.2}s] {line}", start.elapsed().as_secs_f64());
                let _ = file.flush();
                if let Some(c) = console.as_mut() {
                    let _ = writeln!(c, "{line}");
                }
            }
        })
        .ok()?;
    let _ = RUNNING.set(Running { path: path.clone(), done });
    Some(path)
}

/// Waits briefly until everything printed so far is in the file. Call
/// before `std::process::exit`, which does not wait for the copying thread.
pub fn finish() {
    let Some(r) = RUNNING.get() else { return };
    eprintln!("{END_MARK}");
    let until = Instant::now() + Duration::from_millis(500);
    while !r.done.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The first line: program, version, when, and on what system.
fn header(name: &str) -> String {
    format!(
        "{name} {} started {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        crate::time::now_timestamp(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

/// Makes `writer` the process's standard error. Returns where standard error
/// went before (the console), if anywhere.
#[cfg(unix)]
fn redirect_stderr(writer: std::io::PipeWriter) -> Option<Option<std::fs::File>> {
    use std::os::fd::{AsRawFd, FromRawFd};
    // SAFETY: plain descriptor calls; fd 2 is replaced as a whole.
    unsafe {
        let old = libc::dup(2);
        if libc::dup2(writer.as_raw_fd(), 2) < 0 {
            if old >= 0 {
                libc::close(old);
            }
            return None;
        }
        // fd 2 now holds the pipe open; `writer` can go.
        drop(writer);
        Some((old >= 0).then(|| std::fs::File::from_raw_fd(old)))
    }
}

#[cfg(windows)]
fn redirect_stderr(writer: std::io::PipeWriter) -> Option<Option<std::fs::File>> {
    use std::os::windows::io::{FromRawHandle, IntoRawHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{GetStdHandle, SetStdHandle, STD_ERROR_HANDLE};
    // SAFETY: standard-handle calls; the pipe's handle is handed over for
    // the rest of the process and never closed.
    unsafe {
        let old = GetStdHandle(STD_ERROR_HANDLE);
        let handle = writer.into_raw_handle();
        if SetStdHandle(STD_ERROR_HANDLE, handle as _) == 0 {
            return None;
        }
        // A release build has no console: nothing to pass lines on to.
        let console = (!old.is_null() && old != INVALID_HANDLE_VALUE).then(|| std::fs::File::from_raw_handle(old as _));
        Some(console)
    }
}

#[cfg(not(any(unix, windows)))]
fn redirect_stderr(_writer: std::io::PipeWriter) -> Option<Option<std::fs::File>> {
    None
}
