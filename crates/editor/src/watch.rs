//! A session log on disk, and a watchdog that notes when a frame takes far
//! too long. If the editor freezes and has to be killed, `rgx-editor.log`
//! shows what it last did and whether it was stuck in its own code.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A frame still running after this long is reported.
const STALL: Duration = Duration::from_secs(4);

struct Shared {
    file: Mutex<File>,
    start: Instant,
    frame: AtomicU64,
    in_frame: AtomicBool,
}

impl Shared {
    fn write(&self, line: &str) {
        if let Ok(mut f) = self.file.lock() {
            // Flushed at once: the next thing to happen may be a kill.
            let _ = writeln!(f, "[{:8.2}s] {line}", self.start.elapsed().as_secs_f64());
            let _ = f.flush();
        }
    }
}

pub struct Watch {
    shared: Arc<Shared>,
    /// How many of the editor's log lines have been written out.
    written: usize,
}

impl Watch {
    /// Starts logging to `path`, replacing the previous session's file.
    pub fn start(path: &Path) -> Option<Watch> {
        let file = File::create(path).ok()?;
        let shared = Arc::new(Shared {
            file: Mutex::new(file),
            start: Instant::now(),
            frame: AtomicU64::new(0),
            in_frame: AtomicBool::new(false),
        });
        shared.write("editor started");
        let seen = shared.clone();
        std::thread::Builder::new()
            .name("watchdog".into())
            .spawn(move || watch(&seen))
            .ok()?;
        Some(Watch { shared, written: 0 })
    }

    pub fn begin_frame(&self) {
        self.shared.frame.fetch_add(1, Ordering::Relaxed);
        self.shared.in_frame.store(true, Ordering::Relaxed);
    }

    /// Ends the frame and writes any log lines added since the last one.
    pub fn end_frame(&mut self, log: &[String]) {
        for line in log.iter().skip(self.written) {
            self.shared.write(line);
        }
        self.written = log.len();
        self.shared.in_frame.store(false, Ordering::Relaxed);
    }

    pub fn note(&self, line: &str) {
        self.shared.write(line);
    }
}

fn watch(shared: &Shared) {
    let mut last_frame = 0;
    let mut since = Instant::now();
    let mut reported = false;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let frame = shared.frame.load(Ordering::Relaxed);
        if frame != last_frame || !shared.in_frame.load(Ordering::Relaxed) {
            if reported {
                shared.write(&format!("frame {last_frame} finished after {:.1}s", since.elapsed().as_secs_f64()));
            }
            last_frame = frame;
            since = Instant::now();
            reported = false;
        } else if !reported && since.elapsed() >= STALL {
            shared.write(&format!(
                "STALL: frame {frame} has been running for {:.1}s; the editor is stuck in its own update",
                since.elapsed().as_secs_f64()
            ));
            reported = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_new_log_lines_once_and_reports_a_stall() {
        let path = std::env::temp_dir().join(format!("rgx-watch-{}.log", std::process::id()));
        let mut w = Watch::start(&path).unwrap();
        let mut log = vec!["first".to_string()];
        w.begin_frame();
        w.end_frame(&log);
        log.push("second".into());
        w.begin_frame();
        w.end_frame(&log);
        w.begin_frame();
        std::thread::sleep(STALL + Duration::from_millis(1200));
        w.end_frame(&log);
        std::thread::sleep(Duration::from_millis(700));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("first").count(), 1);
        assert_eq!(text.matches("second").count(), 1);
        assert!(text.contains("STALL: frame 3"), "{text}");
        assert!(text.contains("frame 3 finished"), "{text}");
        std::fs::remove_file(path).unwrap();
    }
}
