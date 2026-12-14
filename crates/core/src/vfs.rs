//! Layered, case-insensitive file lookup with per-map overrides.
//!
//! Layers are mounted lowest priority first: the game's archive, the game
//! folder, then each mod. A request for `Graphics/Characters/Hero` while on
//! map 12 checks, in each layer from the top down, `maps/012/Graphics/
//! Characters/Hero` and then the plain path.

use rgx_formats::archive::{Archive, Entry};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

pub trait Source: Send + Sync {
    fn name(&self) -> &str;
    fn paths(&self) -> Vec<String>;
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;
}

pub struct DirSource {
    name: String,
    root: PathBuf,
}

impl DirSource {
    pub fn new(name: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        DirSource { name: name.into(), root: root.into() }
    }
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&e.path(), &rel, out),
            Ok(t) if t.is_file() => out.push(rel),
            _ => {}
        }
    }
}

impl Source for DirSource {
    fn name(&self) -> &str {
        &self.name
    }
    fn paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        walk(&self.root, "", &mut out);
        out
    }
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        std::fs::read(self.root.join(path))
    }
}

pub struct ArchiveSource {
    name: String,
    archive: Archive,
    by_name: HashMap<String, Entry>,
}

impl ArchiveSource {
    pub fn new(name: impl Into<String>, archive: Archive) -> Self {
        let by_name = archive.entries().iter().map(|e| (e.name.clone(), e.clone())).collect();
        ArchiveSource { name: name.into(), archive, by_name }
    }
}

impl Source for ArchiveSource {
    fn name(&self) -> &str {
        &self.name
    }
    fn paths(&self) -> Vec<String> {
        self.by_name.keys().cloned().collect()
    }
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let e = self.by_name.get(path).ok_or(io::ErrorKind::NotFound)?;
        self.archive.read(e).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.0))
    }
}

struct Layer {
    source: Box<dyn Source>,
    /// Lowercased path to the path as the source spells it.
    index: HashMap<String, String>,
}

/// What the game is doing when it asks for a file.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    pub map_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    layer: usize,
    pub path: String,
}

#[derive(Default)]
pub struct Vfs {
    layers: Vec<Layer>,
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_lowercase()
}

impl Vfs {
    pub fn new() -> Self {
        Vfs::default()
    }

    /// Mounts a source above everything mounted so far.
    pub fn mount(&mut self, source: Box<dyn Source>) {
        let index = source.paths().into_iter().map(|p| (normalize(&p), p)).collect();
        self.layers.push(Layer { source, index });
    }

    /// Finds `logical`, trying it as given and then with each extension.
    /// RGSS asks for graphics and audio without one.
    pub fn resolve(&self, logical: &str, exts: &[&str], ctx: Context) -> Option<Resolved> {
        let base = normalize(logical);
        let scoped = ctx.map_id.map(|id| format!("maps/{id:03}/{base}"));
        for (i, layer) in self.layers.iter().enumerate().rev() {
            for stem in scoped.iter().chain(std::iter::once(&base)) {
                let hit = layer.index.get(stem).or_else(|| {
                    exts.iter().find_map(|ext| layer.index.get(&format!("{stem}.{ext}")))
                });
                if let Some(real) = hit {
                    return Some(Resolved { layer: i, path: real.clone() });
                }
            }
        }
        None
    }

    pub fn read(&self, r: &Resolved) -> io::Result<Vec<u8>> {
        self.layers[r.layer].source.read(&r.path)
    }

    pub fn layer_name(&self, r: &Resolved) -> &str {
        self.layers[r.layer].source.name()
    }

    /// Every visible file with the layer that provides it, sorted by path.
    pub fn entries(&self) -> Vec<(String, Resolved)> {
        let mut seen: HashMap<&str, Resolved> = HashMap::new();
        for (i, layer) in self.layers.iter().enumerate().rev() {
            for (key, real) in &layer.index {
                seen.entry(key).or_insert_with(|| Resolved { layer: i, path: real.clone() });
            }
        }
        let mut out: Vec<_> = seen.into_values().map(|r| (r.path.clone(), r)).collect();
        out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(&'static str, Vec<(&'static str, &'static [u8])>);

    impl Source for Mem {
        fn name(&self) -> &str {
            self.0
        }
        fn paths(&self) -> Vec<String> {
            self.1.iter().map(|(p, _)| p.to_string()).collect()
        }
        fn read(&self, path: &str) -> io::Result<Vec<u8>> {
            let hit = self.1.iter().find(|(p, _)| *p == path).ok_or(io::ErrorKind::NotFound)?;
            Ok(hit.1.to_vec())
        }
    }

    fn vfs() -> Vfs {
        let mut v = Vfs::new();
        v.mount(Box::new(Mem(
            "game",
            vec![("Graphics/Characters/Hero.png", b"base"), ("Data/Map001.rvdata2", b"map")],
        )));
        v.mount(Box::new(Mem(
            "mod",
            vec![("maps/012/graphics/characters/hero.PNG", b"cave"), ("Audio/BGM/x.ogg", b"x")],
        )));
        v
    }

    const IMG: &[&str] = &["png", "jpg"];

    #[test]
    fn extensionless_and_case_insensitive() {
        let v = vfs();
        let r = v.resolve("graphics\\characters\\HERO", IMG, Context::default()).unwrap();
        assert_eq!(v.read(&r).unwrap(), b"base");
        assert_eq!(v.layer_name(&r), "game");
    }

    #[test]
    fn map_override_applies_only_on_that_map() {
        let v = vfs();
        let on = v.resolve("Graphics/Characters/Hero", IMG, Context { map_id: Some(12) }).unwrap();
        assert_eq!(v.read(&on).unwrap(), b"cave");
        let off = v.resolve("Graphics/Characters/Hero", IMG, Context { map_id: Some(3) }).unwrap();
        assert_eq!(v.read(&off).unwrap(), b"base");
    }

    #[test]
    fn missing_is_none_and_entries_are_merged() {
        let v = vfs();
        assert!(v.resolve("Graphics/Nope", IMG, Context::default()).is_none());
        assert_eq!(v.entries().len(), 4);
    }
}
