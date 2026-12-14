//! Running the game from the editor: spawns the player as a child process
//! and forwards its output lines over a channel.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

pub struct Running {
    /// The command line, for the log.
    pub command: String,
    child: Child,
    lines: Receiver<String>,
}

/// The command that starts the player for `game_dir`: the player beside the
/// editor (a downloaded build), the built binary in `target/debug`, else
/// `cargo run`.
pub fn player_command(cwd: &Path, game_dir: &Path) -> (PathBuf, Vec<String>) {
    let name = format!("rgx-player{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(&name)));
    let built = cwd.join("target/debug").join(&name);
    let game = game_dir.to_string_lossy().into_owned();
    if let Some(bin) = beside.filter(|b| b.is_file()) {
        (bin, vec![game])
    } else if built.is_file() {
        (built, vec![game])
    } else {
        ("cargo".into(), vec!["run".into(), "-p".into(), "rgx-player".into(), "--".into(), game])
    }
}

fn forward(src: impl Read + Send + 'static, tag: &'static str, tx: Sender<String>) {
    std::thread::spawn(move || {
        for line in BufReader::new(src).lines() {
            let Ok(line) = line else { break };
            if tx.send(format!("[game{tag}] {line}")).is_err() {
                break;
            }
        }
    });
}

impl Running {
    pub fn start(game_dir: &Path) -> Result<Running, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let (program, args) = player_command(&cwd, game_dir);
        let mut child = Command::new(&program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", program.display()))?;
        let (tx, lines) = channel();
        if let Some(out) = child.stdout.take() {
            forward(out, "", tx.clone());
        }
        if let Some(err) = child.stderr.take() {
            forward(err, ":err", tx);
        }
        let command = format!("{} {}", program.display(), args.join(" "));
        Ok(Running { command, child, lines })
    }

    /// New output lines since the last call.
    pub fn drain(&self) -> Vec<String> {
        self.lines.try_iter().collect()
    }

    /// `Some(status text)` once the process has ended.
    pub fn finished(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.to_string()),
            Ok(None) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_cargo() {
        let dir = std::env::temp_dir().join(format!("rgx-play-test-{}", std::process::id()));
        let (p, a) = player_command(&dir, Path::new("game"));
        assert_eq!(p, PathBuf::from("cargo"));
        assert_eq!(a, vec!["run", "-p", "rgx-player", "--", "game"]);
    }
}
