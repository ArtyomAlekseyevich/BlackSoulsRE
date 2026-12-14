//! Display-only translations for names shown in the editor.
//!
//! Reads every `Translations/*.tsv` the game and mods provide: tab-separated
//! `source`, `translation`, with `\n`, `\t` and `\\` escapes and `#` comment
//! lines. Nothing here changes game data; scripts read tags out of names, so
//! the original is what gets edited and saved.

use rgx_core::vfs::{Resolved, Vfs};
use std::collections::HashMap;

#[derive(Default)]
pub struct Table {
    map: HashMap<String, String>,
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

impl Table {
    pub fn parse(&mut self, text: &str) {
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split('\t');
            let (Some(source), Some(target)) = (fields.next(), fields.next()) else { continue };
            if !source.is_empty() && !target.is_empty() {
                self.map.insert(unescape(source), unescape(target));
            }
        }
    }

    pub fn load(vfs: &Vfs, files: &[(String, Resolved)]) -> Table {
        let mut table = Table::default();
        for (path, found) in files {
            let lower = path.to_lowercase();
            if lower.starts_with("translations/") && lower.ends_with(".tsv") {
                if let Ok(bytes) = vfs.read(found) {
                    table.parse(&String::from_utf8_lossy(&bytes));
                }
            }
        }
        table
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// The translation of `text`, if there is one. Surrounding spaces are
    /// ignored when matching.
    pub fn get(&self, text: &str) -> Option<&str> {
        self.map.get(text).or_else(|| self.map.get(text.trim())).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_escapes_comments_and_empty_targets() {
        let mut t = Table::default();
        t.parse("# header\nfoo\tbar\tname\twhere\nline\\none\ttwo\\tcols\nempty\t\tname\n\nsolo\n");
        assert_eq!(t.len(), 2);
        assert_eq!(t.get("foo"), Some("bar"));
        assert_eq!(t.get("line\none"), Some("two\tcols"));
        assert_eq!(t.get("empty"), None, "an empty translation is not an entry");
        assert_eq!(t.get("  foo "), Some("bar"), "padding is ignored");
        assert_eq!(t.get("missing"), None);
    }
}
