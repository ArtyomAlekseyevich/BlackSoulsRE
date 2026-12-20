//! Updates: asks GitHub for the latest release and, when it is newer, can
//! download and install it over this copy.
//!
//! The download and unpacking use the system's own `curl` and `tar` (both
//! part of Windows 10 and later, and of every Linux), so no network or
//! archive code ships with the launcher. Installing copies the new package's
//! files over the folder the launcher is in; each replaced file is first
//! renamed to `<name>.rgx-old` (Windows allows that even for a running
//! program), so a failed copy can be rolled back, and the leftovers are
//! deleted the next time the launcher starts. Settings, saves, logs and the
//! editor's own mod are not in the package, so they are never touched; the
//! bundled mods are replaced.
//!
//! `RGX_UPDATE_URL` points the check somewhere else (a local test server).

use std::path::{Path, PathBuf};
use std::process::Command;

pub const REPO: &str = "ArtyomAlekseyevich/BlackSoulsRE";
const OLD_SUFFIX: &str = ".rgx-old";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// "v0.2.3".
    pub tag: String,
    /// The package for this system.
    pub url: String,
    /// The release's page, for its notes.
    pub page: String,
}

/// The package name's ending for this system.
fn package_suffix() -> &'static str {
    if cfg!(windows) {
        "-windows-x86_64.zip"
    } else {
        "-linux-x86_64.tar.gz"
    }
}

/// `curl` with no console window popping up on Windows.
fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn run(c: &mut Command) -> Result<Vec<u8>, String> {
    let out = c.output().map_err(|e| format!("could not run {:?}: {e}", c.get_program()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{:?} failed: {}", c.get_program(), err.trim()));
    }
    Ok(out.stdout)
}

/// The latest release, if it is newer than this build.
pub fn check() -> Result<Option<Release>, String> {
    let url = std::env::var("RGX_UPDATE_URL")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases/latest"));
    let body = run(command("curl").args([
        "-fsSL",
        "--max-time",
        "15",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "User-Agent: rgx-launcher",
        &url,
    ]))?;
    let body = String::from_utf8_lossy(&body);
    let release = parse(&body).ok_or("the release information could not be read")?;
    let newer = version(&release.tag) > version(env!("CARGO_PKG_VERSION"));
    eprintln!("update check: latest {}, this {}{}", release.tag, env!("CARGO_PKG_VERSION"), if newer { ", newer" } else { "" });
    Ok(newer.then_some(release))
}

/// The tag and this system's package from GitHub's release JSON. Reads just
/// the few strings it needs rather than parsing all of it.
fn parse(json: &str) -> Option<Release> {
    let tag = string_after(json, "\"tag_name\"")?;
    let page = string_after(json, "\"html_url\"").unwrap_or_else(|| format!("https://github.com/{REPO}/releases/tag/{tag}"));
    let mut rest = json;
    while let Some(i) = rest.find("\"browser_download_url\"") {
        rest = &rest[i + 1..];
        let url = string_after(rest, "browser_download_url\"")?;
        if url.ends_with(package_suffix()) {
            return Some(Release { tag, url, page });
        }
    }
    None
}

/// The JSON string value after `key` (which includes its quotes).
fn string_after(json: &str, key: &str) -> Option<String> {
    let after = &json[json.find(key)? + key.len()..];
    let after = after.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '/' => out.push('/'),
                'n' => out.push('\n'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// "v1.2.3" or "1.2.3" as numbers, for comparing.
fn version(s: &str) -> (u32, u32, u32) {
    let mut parts = s.trim_start_matches('v').split(['.', '-']).map(|p| p.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// The folder this copy runs from, which an update replaces.
pub fn install_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.canonicalize().unwrap_or(exe);
    exe.parent().map(Path::to_path_buf).ok_or_else(|| "no install folder".into())
}

/// Downloads `release` and installs it into `dir`. On failure everything
/// replaced so far is put back.
pub fn install(release: &Release, dir: &Path) -> Result<(), String> {
    let work = dir.join("update-download");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)
        .map_err(|e| format!("cannot write to {} ({e}). Download the update from its page instead.", dir.display()))?;
    let result = download_and_copy(release, dir, &work);
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn download_and_copy(release: &Release, dir: &Path, work: &Path) -> Result<(), String> {
    let package = work.join(format!("package{}", package_suffix()));
    eprintln!("update: downloading {}", release.url);
    run(command("curl").args(["-fsSL", "--max-time", "600", "-o"]).arg(&package).arg(&release.url))?;
    let unpacked = work.join("unpacked");
    std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
    run(command("tar").arg("-xf").arg(&package).arg("-C").arg(&unpacked))?;
    // The package holds one folder, BlackSoulsRE-<tag>-<system>.
    let root = std::fs::read_dir(&unpacked)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .ok_or("the download holds no program folder")?;
    let launcher = format!("rgx-launcher{}", std::env::consts::EXE_SUFFIX);
    if !root.join(&launcher).is_file() {
        return Err("the download is not a Black Souls RE package".into());
    }
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    let mut replaced: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for rel in &files {
        if let Err(e) = replace(&root.join(rel), &dir.join(rel), &mut replaced) {
            roll_back(&replaced);
            return Err(format!("could not update {}: {e}", rel.display()));
        }
    }
    eprintln!("update: installed {} ({} files)", release.tag, files.len());
    Ok(())
}

/// Copies `from` over `to`, keeping the old file aside to roll back to.
fn replace(from: &Path, to: &Path, replaced: &mut Vec<(PathBuf, Option<PathBuf>)>) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let backup = if to.exists() {
        let backup = PathBuf::from(format!("{}{OLD_SUFFIX}", to.display()));
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(to, &backup)?;
        Some(backup)
    } else {
        None
    };
    replaced.push((to.to_path_buf(), backup));
    std::fs::copy(from, to)?;
    Ok(())
}

fn roll_back(replaced: &[(PathBuf, Option<PathBuf>)]) {
    for (path, backup) in replaced.iter().rev() {
        let _ = std::fs::remove_file(path);
        if let Some(b) = backup {
            let _ = std::fs::rename(b, path);
        }
    }
}

/// Every file under `dir`, relative to `root`.
fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_path_buf());
        }
    }
}

/// Deletes what the last update set aside, now that nothing runs from it.
pub fn clean_up(dir: &Path) {
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    for rel in files {
        if rel.to_string_lossy().ends_with(OLD_SUFFIX) {
            let _ = std::fs::remove_file(dir.join(rel));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"url":"x","html_url":"https://github.com/o/r/releases/tag/v0.3.0","tag_name":"v0.3.0",
        "assets":[{"name":"a","browser_download_url":"https://github.com/o/r/releases/download/v0.3.0/BlackSoulsRE-v0.3.0-linux-x86_64.tar.gz"},
                  {"name":"b","browser_download_url": "https:\/\/github.com\/o\/r\/releases\/download\/v0.3.0\/BlackSoulsRE-v0.3.0-windows-x86_64.zip"}]}"#;

    #[test]
    fn reads_tag_and_this_systems_package() {
        let r = parse(SAMPLE).unwrap();
        assert_eq!(r.tag, "v0.3.0");
        assert_eq!(r.page, "https://github.com/o/r/releases/tag/v0.3.0");
        assert!(r.url.ends_with(package_suffix()));
        assert!(r.url.starts_with("https://github.com/o/r/releases/download/v0.3.0/"));
    }

    #[test]
    fn compares_versions() {
        assert!(version("v0.2.10") > version("0.2.9"));
        assert!(version("v1.0.0") > version("0.9.9"));
        assert_eq!(version("v0.2.1"), version("0.2.1"));
    }

    #[test]
    fn replace_and_roll_back() {
        let dir = std::env::temp_dir().join(format!("rgx-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("new/sub")).unwrap();
        std::fs::write(dir.join("new/a"), "new a").unwrap();
        std::fs::write(dir.join("new/sub/b"), "new b").unwrap();
        std::fs::write(dir.join("a"), "old a").unwrap();
        let mut replaced = Vec::new();
        replace(&dir.join("new/a"), &dir.join("a"), &mut replaced).unwrap();
        replace(&dir.join("new/sub/b"), &dir.join("sub/b"), &mut replaced).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a")).unwrap(), "new a");
        roll_back(&replaced);
        assert_eq!(std::fs::read_to_string(dir.join("a")).unwrap(), "old a");
        assert!(!dir.join("sub/b").exists());

        replace(&dir.join("new/a"), &dir.join("a"), &mut Vec::new()).unwrap();
        assert!(dir.join(format!("a{OLD_SUFFIX}")).exists());
        clean_up(&dir);
        assert!(!dir.join(format!("a{OLD_SUFFIX}")).exists());
        assert_eq!(std::fs::read_to_string(dir.join("a")).unwrap(), "new a");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
