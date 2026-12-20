//! "Report a problem": packs the logs and settings into one zip in the home
//! folder, shows it in the file manager and opens a new GitHub issue with a
//! form to fill in, so sending a bug in is a drag and drop.

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use rgx_core::{home, mods, rtp, sessionlog};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where issues go.
pub const ISSUES_URL: &str = "https://github.com/ArtyomAlekseyevich/BlackSoulsRE/issues/new";

/// Files much bigger than this keep only their end, where the trouble is.
const MAX_FILE: usize = 2 << 20;

/// Writes the report zip into `home` and returns its path.
pub fn make(home_dir: &Path, game: Option<&Path>) -> Result<PathBuf, String> {
    let mut files: Vec<(String, Vec<u8>)> = vec![("system.txt".into(), system_text(home_dir, game).into_bytes())];
    let mut names = vec!["rgx-crash.log".to_string(), home::SETTINGS_FILE.to_string()];
    for program in ["rgx-player", "rgx-editor", "rgx-launcher"] {
        for p in [sessionlog::path(home_dir, program), sessionlog::old_path(home_dir, program)] {
            names.push(p.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    for name in names {
        if let Ok(mut bytes) = std::fs::read(home_dir.join(&name)) {
            if bytes.len() > MAX_FILE {
                let cut = bytes.len() - MAX_FILE;
                bytes.drain(..cut);
                bytes.splice(0..0, format!("[first {cut} bytes left out]\n").into_bytes());
            }
            files.push((name, bytes));
        }
    }
    let stamp = rgx_core::time::now_timestamp().replace(['-', ':'], "").replace(' ', "-").replace("-UTC", "");
    let path = home_dir.join(format!("rgx-report-{stamp}.zip"));
    std::fs::write(&path, zip(&files)).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(path)
}

/// What the logs do not say: versions, where things are, what is switched on.
fn system_text(home_dir: &Path, game: Option<&Path>) -> String {
    let mut out = format!(
        "Black Souls RE {}\nsystem: {} {}\nhome: {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        home_dir.display()
    );
    match game {
        Some(dir) => {
            let ver = std::fs::read_to_string(dir.join("ver.txt")).unwrap_or_default();
            out += &format!("game: {} (version {})\n", dir.display(), ver.lines().next().unwrap_or("?").trim());
            out += &format!("game needs RTP: {}\n", rtp::needed(dir));
        }
        None => out += "game: not chosen\n",
    }
    out += &format!("rtp: {}\n", rtp::find(home_dir).map_or("not found".into(), |d| d.display().to_string()));
    for m in mods::list(&home_dir.join("mods")) {
        out += &format!("mod: {} ({})\n", m.name, if m.enabled { "on" } else { "off" });
    }
    out
}

/// The new-issue page, with a form to fill in.
pub fn issue_url(report: &Path) -> String {
    let name = report.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let body = format!(
        "**What happened?**\n\n\n**What were you doing just before?**\n\n\n**Logs:** drag `{name}` (in the folder that just opened) into this box. It holds the logs and settings; they show your folder paths, nothing else personal.\n\nBlack Souls RE {} on {} {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    format!("{ISSUES_URL}?body={}", percent_encode(&body))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// A zip archive of `files`, deflated. Enough of the format for any unzip
/// tool: local headers, central directory, end record; no zip64.
fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let mut crc = Crc::new();
        crc.update(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).expect("writing to memory");
        let packed = enc.finish().expect("writing to memory");
        let offset = out.len() as u32;
        let common = |v: &mut Vec<u8>| {
            v.extend_from_slice(&20u16.to_le_bytes()); // version needed
            v.extend_from_slice(&0x0800u16.to_le_bytes()); // flags: UTF-8 names
            v.extend_from_slice(&8u16.to_le_bytes()); // deflate
            v.extend_from_slice(&0u16.to_le_bytes()); // time
            v.extend_from_slice(&0x21u16.to_le_bytes()); // date: 1980-01-01
            v.extend_from_slice(&crc.sum().to_le_bytes());
            v.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            v.extend_from_slice(&(data.len() as u32).to_le_bytes());
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // extra
        };
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);

        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // made by
        common(&mut central);
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        central.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_opens_with_unzip() {
        let dir = std::env::temp_dir().join(format!("rgx-report-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let big = "line of log\n".repeat(5000);
        let path = dir.join("r.zip");
        std::fs::write(&path, zip(&[("a.txt".into(), b"hello".to_vec()), ("b.log".into(), big.clone().into_bytes())])).unwrap();
        let ok = std::process::Command::new("unzip").arg("-q").arg(&path).arg("-d").arg(&dir).status();
        if let Ok(status) = ok {
            assert!(status.success());
            assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "hello");
            assert_eq!(std::fs::read_to_string(dir.join("b.log")).unwrap(), big);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_holds_logs_and_settings() {
        let home = std::env::temp_dir().join(format!("rgx-report-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        for name in ["rgx-player.log", "rgx-player.old.log", "rgx-crash.log", "rgx.toml", "unrelated.txt"] {
            std::fs::write(home.join(name), name).unwrap();
        }
        let path = make(&home, None).unwrap();
        assert!(path.file_name().unwrap().to_string_lossy().starts_with("rgx-report-"));
        if let Ok(out) = std::process::Command::new("unzip").arg("-Z1").arg(&path).output() {
            let list = String::from_utf8_lossy(&out.stdout);
            for name in ["system.txt", "rgx-player.log", "rgx-player.old.log", "rgx-crash.log", "rgx.toml"] {
                assert!(list.lines().any(|l| l == name), "{name} missing from {list}");
            }
            assert!(!list.contains("unrelated"));
        }
        assert!(issue_url(&path).contains("rgx-report-"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn encodes_issue_text() {
        assert_eq!(percent_encode("a b/é\n"), "a%20b%2F%C3%A9%0A");
    }
}
