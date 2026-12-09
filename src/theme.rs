//! Theme loading — Phase 4a (Zed asset compatibility).
//!
//! Per the plugin-strategy decision in the README: Zed *themes* are plain
//! JSON and fully portable, so lighted reads them straight from Zed's
//! extensions directory (`~/.local/share/zed/extensions/{installed,work}`).
//!
//! Selection order:
//!   1. `LIGHTED_THEME` env var — either a path to a theme JSON file, or a
//!      name substring to search for (e.g. `LIGHTED_THEME=zedokai`).
//!   2. The first theme found in Zed's extensions dirs (sorted, so
//!      deterministic).
//!   3. A built-in default palette (the classic dark One-ish scheme).
//!
//! What we extract from a Zed theme:
//!   - `editor.background` / `editor.foreground`
//!   - the `syntax` scope table (keyword, string, comment, …) — these keys
//!     line up with tree-sitter *capture* names, which is what makes Zed
//!     themes drop onto query-based highlighting (see `highlight.rs`)
//!   - diagnostic colors (error/warning/info/hint)
//!   - version-control colors (modified/created/deleted)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// An RGB color, channels 0-255.
pub type Rgb = (u8, u8, u8);

/// A fully resolved color scheme for the whole UI.
#[derive(Debug, Clone)]
pub struct Theme {
    pub name: String,
    pub background: Rgb,
    pub foreground: Rgb,
    /// Zed syntax scope name -> color ("keyword", "string", "comment", …).
    pub syntax: HashMap<String, Rgb>,
    pub error: Rgb,
    pub warning: Rgb,
    pub info: Rgb,
    pub hint: Rgb,
    pub modified: Rgb,
    pub created: Rgb,
    pub deleted: Rgb,
}

impl Theme {
    /// Load the active theme (see module docs for the selection order).
    pub fn load() -> Theme {
        if let Ok(want) = std::env::var("LIGHTED_THEME") {
            if let Some(theme) = Self::named(&want) {
                return theme;
            }
            eprintln!("lighted: theme '{want}' not found");
        }
        Self::search("").unwrap_or_else(Self::default)
    }

    /// The theme `want` names: the path of a theme file, or part of the
    /// file name of one of the installed Zed themes.
    pub fn named(want: &str) -> Option<Theme> {
        let path = PathBuf::from(want);
        if path.is_file()
            && let Some(theme) = Self::load_file(&path)
        {
            return Some(theme);
        }
        if want.trim().is_empty() {
            return None;
        }
        Self::search(want.trim())
    }

    /// The built-in fallback palette, used when no Zed theme is found.
    pub fn default() -> Theme {
        let mut syntax = HashMap::new();
        // The classic dark palette lighted started with (Phase 3a), plus a
        // few extra scopes so query captures have something to land on.
        syntax.insert("keyword".into(), (0xFF, 0x7B, 0xCD)); // pink
        syntax.insert("string".into(), (0x98, 0xC3, 0x79)); // green
        syntax.insert("comment".into(), (0x5C, 0x63, 0x70)); // gray
        syntax.insert("number".into(), (0xD1, 0x9A, 0x66)); // orange
        syntax.insert("type".into(), (0x61, 0xAF, 0xEF)); // blue
        syntax.insert("function".into(), (0xE5, 0xC0, 0x7B)); // yellow
        syntax.insert("constant".into(), (0xD1, 0x9A, 0x66)); // orange
        syntax.insert("property".into(), (0xE0, 0x6C, 0x75)); // red-ish
        syntax.insert("operator".into(), (0x56, 0xB6, 0xC2)); // cyan
        syntax.insert("punctuation".into(), (0xAB, 0xB2, 0xAB)); // soft gray
        syntax.insert("attribute".into(), (0xC6, 0x78, 0xDD)); // purple
        syntax.insert("variable".into(), (0xE0, 0x6C, 0x75)); // red-ish
        // Scopes that markup and data languages use.
        syntax.insert("tag".into(), (0xE0, 0x6C, 0x75)); // red-ish
        syntax.insert("constructor".into(), (0x61, 0xAF, 0xEF)); // blue
        syntax.insert("boolean".into(), (0xD1, 0x9A, 0x66)); // orange
        syntax.insert("label".into(), (0xC6, 0x78, 0xDD)); // purple
        syntax.insert("title".into(), (0x61, 0xAF, 0xEF)); // blue
        syntax.insert("link_uri".into(), (0x56, 0xB6, 0xC2)); // cyan
        syntax.insert("link_text".into(), (0x98, 0xC3, 0x79)); // green
        Theme {
            name: "lighted-default".to_string(),
            background: (0x1C, 0x1C, 0x21),
            foreground: (0xD4, 0xD4, 0xD4),
            syntax,
            error: (0xF4, 0x47, 0x47),
            warning: (0xE5, 0xC0, 0x7B),
            info: (0x61, 0xAF, 0xEF),
            hint: (0x8A, 0x8A, 0x8A),
            modified: (0xE5, 0xC0, 0x7B),
            created: (0x98, 0xC3, 0x79),
            deleted: (0xF4, 0x47, 0x47),
        }
    }

    /// Search Zed's extensions directories for theme JSONs. `needle` (may be
    /// empty) filters by file-name substring, case-insensitively. Returns the
    /// first match in deterministic order (`installed/` before `work/`, then
    /// sorted by path).
    fn search(needle: &str) -> Option<Theme> {
        let needle = needle.to_lowercase();
        let mut candidates: Vec<PathBuf> = Vec::new();
        for base in zed_extension_dirs() {
            for sub in ["installed", "work"] {
                let ext_dir = base.join(sub);
                let Ok(exts) = std::fs::read_dir(&ext_dir) else {
                    continue;
                };
                let mut paths: Vec<PathBuf> = exts
                    .flatten()
                    .map(|e| e.path().join("themes"))
                    .filter(|p| p.is_dir())
                    .flat_map(|themes_dir| {
                        std::fs::read_dir(themes_dir)
                            .into_iter()
                            .flatten()
                            .flatten()
                            .map(|f| f.path())
                    })
                    .filter(|p| p.extension().is_some_and(|e| e == "json"))
                    .collect();
                paths.sort();
                candidates.append(&mut paths);
            }
        }
        for path in candidates {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !needle.is_empty() && !stem.contains(&needle) {
                continue;
            }
            if let Some(theme) = Self::load_file(&path) {
                return Some(theme);
            }
        }
        None
    }

    /// Parse one Zed theme JSON file into a `Theme`, falling back to the
    /// built-in defaults for anything missing.
    fn load_file(path: &Path) -> Option<Theme> {
        let raw = std::fs::read_to_string(path).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".into());
        Some(Self::from_zed_json(&name, &value))
    }

    /// Extract colors from a Zed theme document. Structure (verified against
    /// zedokai + zedokai-darkest-machine):
    ///
    /// ```json
    /// { "name": "...", "themes": [ { "name": "...", "style": { ... } } ] }
    /// ```
    ///
    /// where `style` maps semantic keys (`editor.background`, `error`, …) to
    /// `#rrggbb(aa)` strings, plus a nested `syntax` object of
    /// `{ "<scope>": { "color": "#rrggbb" } }`.
    fn from_zed_json(name: &str, value: &Value) -> Theme {
        let mut theme = Theme::default();
        theme.name = name.to_string();

        // The first variant is what Zed shows for this theme.
        let Some(style) = value["themes"]
            .as_array()
            .and_then(|v| v.first())
            .map(|v| &v["style"])
        else {
            return theme;
        };
        let Some(style) = style.as_object() else {
            return theme;
        };

        let pick = |key: &str, slot: &mut Rgb| {
            if let Some(rgb) = style.get(key).and_then(Value::as_str).and_then(parse_hex) {
                *slot = rgb;
            }
        };
        pick("editor.background", &mut theme.background);
        pick("editor.foreground", &mut theme.foreground);
        pick("error", &mut theme.error);
        pick("warning", &mut theme.warning);
        pick("info", &mut theme.info);
        pick("hint", &mut theme.hint);
        pick("modified", &mut theme.modified);
        pick("created", &mut theme.created);
        pick("deleted", &mut theme.deleted);

        // Syntax scopes: { "keyword": { "color": "#ff6d7e" }, ... }
        if let Some(syntax) = style.get("syntax").and_then(Value::as_object) {
            for (scope, spec) in syntax {
                let color = spec
                    .get("color")
                    .and_then(Value::as_str)
                    .and_then(parse_hex);
                if let Some(rgb) = color {
                    theme.syntax.insert(scope.clone(), rgb);
                }
            }
        }
        theme
    }
}

/// Candidate Zed data directories (XDG-compliant, like Zed itself).
/// Shared with `highlight.rs`, which looks for `highlights.scm` assets.
pub(crate) fn zed_extension_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(data) = std::env::var("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(data));
    } else if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share"));
    }
    dirs.into_iter().map(|d| d.join("zed/extensions")).collect()
}

/// Parse `#rrggbb` or `#rrggbbaa` (alpha ignored) into RGB.
fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.strip_prefix('#')?;
    let bytes = s.as_bytes();
    match bytes.len() {
        6 | 8 => {}
        _ => return None,
    }
    let channel = |i: usize| {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        Some((hi * 16 + lo) as u8)
    };
    Some((channel(0)?, channel(2)?, channel(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_hex("#ff6d7e"), Some((0xFF, 0x6D, 0x7E)));
        assert_eq!(parse_hex("#F2FFFC"), Some((0xF2, 0xFF, 0xFC)));
        // 8-digit (alpha) forms parse, alpha ignored.
        assert_eq!(parse_hex("#f2fffc1a"), Some((0xF2, 0xFF, 0xFC)));
        assert_eq!(parse_hex("ff6d7e"), None); // no '#'
        assert_eq!(parse_hex("#fff"), None); // shorthand unsupported
        assert_eq!(parse_hex("#gggggg"), None); // not hex
    }

    #[test]
    fn parses_zed_theme_structure() {
        let json = serde_json::json!({
            "name": "test-theme",
            "themes": [{
                "name": "test-theme",
                "appearance": "dark",
                "style": {
                    "editor.background": "#171B1F",
                    "editor.foreground": "#f2fffc",
                    "error": "#ff6d7e",
                    "modified": "#ffb270",
                    "syntax": {
                        "keyword": { "color": "#ff6d7e", "font_style": "italic" },
                        "string": { "color": "#ffed72" },
                        "broken": { "not_a_color": true }
                    }
                }
            }]
        });
        let theme = Theme::from_zed_json("test-theme", &json);
        assert_eq!(theme.background, (0x17, 0x1B, 0x1F));
        assert_eq!(theme.foreground, (0xF2, 0xFF, 0xFC));
        assert_eq!(theme.error, (0xFF, 0x6D, 0x7E));
        assert_eq!(theme.modified, (0xFF, 0xB2, 0x70));
        assert_eq!(theme.syntax.get("keyword"), Some(&(0xFF, 0x6D, 0x7E)));
        assert_eq!(theme.syntax.get("string"), Some(&(0xFF, 0xED, 0x72)));
        // Malformed entries are skipped, defaults for untouched keys remain.
        assert!(!theme.syntax.contains_key("broken"));
        assert_eq!(theme.name, "test-theme");
    }

    #[test]
    fn malformed_json_falls_back_to_defaults() {
        let json = serde_json::json!({ "not": "a zed theme" });
        let theme = Theme::from_zed_json("weird", &json);
        assert_eq!(theme.name, "weird");
        // Defaults survive: foreground is still the built-in light gray.
        assert_eq!(theme.foreground, (0xD4, 0xD4, 0xD4));
        assert!(theme.syntax.contains_key("keyword"));
    }

    #[test]
    fn load_never_panics() {
        // Whether or not Zed is installed, load() must return a usable theme.
        let theme = Theme::load();
        assert!(!theme.name.is_empty());
        assert!(!theme.syntax.is_empty());
    }
}
