//! Theme loading — Phase 4a (Zed asset compatibility).
//!
//! Per the plugin-strategy decision in docs/DEVELOPMENT.md: Zed *themes* are plain
//! JSON and fully portable, so lighted reads them straight from its own
//! themes folder (`~/.config/lighted/themes`), where any Zed theme file
//! can be put, and from Zed's extensions directory
//! (`~/.local/share/zed/extensions/{installed,work}`, on a Mac
//! `~/Library/Application Support/Zed/extensions/…`).
//!
//! A theme file holds a family of variants ("Ayu Dark", "Ayu Light", …).
//! A theme is asked for by a variant's name, by part of a file's name (its
//! first variant: what Zed shows for it), or by part of a variant's name;
//! see `pick`.
//!
//! Selection order:
//!   1. The `theme` setting, then the `LIGHTED_THEME` env var — either a
//!      path to a theme JSON file, or a name to search for (e.g.
//!      `LIGHTED_THEME=zedokai`).
//!   2. Otherwise the built-in palette (lighted's own warm dark one; see
//!      `Theme::default`). Theme files found are only used when asked for
//!      by name: one put in the folder does not change the colors.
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
    /// Indent guides, and those of the block the cursor is in (Zed's
    /// `editor.indent_guide` and `editor.indent_guide_active`, laid over
    /// the background). `None`: faded from the foreground.
    pub indent_guide: Option<Rgb>,
    pub indent_guide_active: Option<Rgb>,
}

impl Theme {
    /// Is the background dark (by its perceived brightness)? (A Mac's
    /// title bar is drawn to match.)
    #[cfg(any(target_os = "macos", test))]
    pub fn is_dark(&self) -> bool {
        let (r, g, b) = self.background;
        let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        luma < 128.0
    }

    /// Load the active theme (see module docs for the selection order).
    pub fn load() -> Theme {
        let want =
            crate::platform::var_os("LIGHTED_THEME").and_then(|want| want.into_string().ok());
        if let Some(want) = want {
            if let Some(theme) = Self::named(&want) {
                return theme;
            }
            eprintln!("lighted: theme '{want}' not found");
        }
        Self::default()
    }

    /// The theme `want` names: the path of a theme file, or the name of a
    /// theme or one of its variants (see `pick`).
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

    /// The built-in palette, used when no theme is asked for (or the one
    /// asked for is not found).
    pub fn default() -> Theme {
        // lighted's own palette: a warm, slightly plum-tinted dark, with
        // saturated pink keywords, yellow strings, green functions, cyan
        // types and purple numbers. In the spirit of the Monokai family,
        // but its values are lighted's own (none is taken from another
        // theme). Every color is easy to read on the background; comments
        // are quieter on purpose.
        const PINK: Rgb = (0xEE, 0x6F, 0x9C);
        const YELLOW: Rgb = (0xEB, 0xC7, 0x6F);
        const GREEN: Rgb = (0x9B, 0xD2, 0x7B);
        const CYAN: Rgb = (0x6D, 0xCF, 0xDB);
        const PURPLE: Rgb = (0xB3, 0x9A, 0xEB);
        const ORANGE: Rgb = (0xF2, 0x95, 0x5E);
        const RED: Rgb = (0xF2, 0x5F, 0x7A);
        const TEXT: Rgb = (0xED, 0xE8, 0xE3);
        const COMMENT: Rgb = (0x7A, 0x74, 0x7E);
        const MUTED: Rgb = (0xA2, 0x9D, 0xA5);
        let mut syntax = HashMap::new();
        syntax.insert("keyword".into(), PINK);
        syntax.insert("operator".into(), PINK);
        syntax.insert("string".into(), YELLOW);
        syntax.insert("comment".into(), COMMENT);
        syntax.insert("number".into(), PURPLE);
        syntax.insert("constant".into(), PURPLE);
        syntax.insert("boolean".into(), PURPLE);
        syntax.insert("type".into(), CYAN);
        syntax.insert("constructor".into(), CYAN);
        syntax.insert("attribute".into(), CYAN);
        syntax.insert("function".into(), GREEN);
        syntax.insert("property".into(), TEXT);
        syntax.insert("variable".into(), TEXT);
        syntax.insert("punctuation".into(), MUTED);
        // Scopes that markup and data languages use.
        syntax.insert("tag".into(), PINK);
        syntax.insert("label".into(), ORANGE);
        syntax.insert("title".into(), YELLOW);
        syntax.insert("link_uri".into(), CYAN);
        syntax.insert("link_text".into(), GREEN);
        Theme {
            name: "lighted-default".to_string(),
            background: (0x22, 0x1F, 0x26),
            foreground: TEXT,
            syntax,
            error: RED,
            warning: ORANGE,
            info: CYAN,
            hint: (0x8D, 0x88, 0x90),
            modified: ORANGE,
            created: GREEN,
            deleted: RED,
            indent_guide: None,
            indent_guide_active: None,
        }
    }

    /// Search the theme files (see `theme_files`) for the theme `needle`
    /// names (see `pick`).
    fn search(needle: &str) -> Option<Theme> {
        let files: Vec<(String, Value)> = theme_files()
            .into_iter()
            .filter_map(|path| {
                let stem = path.file_stem()?.to_string_lossy().to_string();
                let raw = std::fs::read_to_string(&path).ok()?;
                Some((stem, serde_json::from_str(&raw).ok()?))
            })
            .collect();
        let (file, variant) = pick(needle, &files)?;
        let (stem, value) = &files[file];
        Some(Self::from_zed_variant(stem, value, variant))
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
        Some(Self::from_zed_variant(&name, &value, 0))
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
    #[cfg(test)]
    fn from_zed_json(name: &str, value: &Value) -> Theme {
        Self::from_zed_variant(name, value, 0)
    }

    /// The theme of variant `index` in a Zed theme document, named after
    /// the variant (or `name`, the file's, when it has none).
    fn from_zed_variant(name: &str, value: &Value, index: usize) -> Theme {
        let mut theme = Theme::default();
        let Some(variant) = value["themes"].as_array().and_then(|v| v.get(index)) else {
            theme.name = name.to_string();
            return theme;
        };
        theme.name = variant["name"].as_str().unwrap_or(name).to_string();
        let style = &variant["style"];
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
        let over = |key: &str| {
            let color = style.get(key).and_then(Value::as_str)?;
            parse_hex_over(color, theme.background)
        };
        theme.indent_guide = over("editor.indent_guide");
        theme.indent_guide_active = over("editor.indent_guide_active");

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

/// The names of the variants in a Zed theme document.
fn variant_names(value: &Value) -> Vec<&str> {
    value["themes"]
        .as_array()
        .map(|variants| {
            variants
                .iter()
                .map(|variant| variant["name"].as_str().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default()
}

/// Which theme `needle` asks for among `files` (each a file's name without
/// `.json`, and its document): the file and the variant. In order of
/// preference: a variant of that name ("ayu light"); a file with it in its
/// name, which means its first variant ("zedokai"); a variant with it in its
/// name. Case does not count. An empty `needle` names none.
fn pick(needle: &str, files: &[(String, Value)]) -> Option<(usize, usize)> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let mut by_file = None;
    let mut by_part = None;
    for (file, (stem, value)) in files.iter().enumerate() {
        if by_file.is_none() && stem.to_lowercase().contains(&needle) {
            by_file = Some((file, 0));
        }
        for (variant, name) in variant_names(value).into_iter().enumerate() {
            let name = name.to_lowercase();
            if name == needle {
                return Some((file, variant));
            }
            if by_part.is_none() && name.contains(&needle) {
                by_part = Some((file, variant));
            }
        }
    }
    by_file.or(by_part)
}

/// lighted's own themes folder: `themes` in its config directory.
pub(crate) fn lighted_themes_dir() -> Option<PathBuf> {
    Some(crate::app::keymap::config_dir()?.join("themes"))
}

/// Every theme file there is, in the order they are searched: those in
/// lighted's own folder, then those of Zed's extensions (`installed/`
/// before `work/`), each sorted by path.
fn theme_files() -> Vec<PathBuf> {
    let json_in = |dir: &Path| -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        paths
    };
    let mut files: Vec<PathBuf> = lighted_themes_dir()
        .map(|dir| json_in(&dir))
        .unwrap_or_default();
    for base in zed_extension_dirs() {
        for sub in ["installed", "work"] {
            let Ok(extensions) = std::fs::read_dir(base.join(sub)) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = extensions
                .flatten()
                .flat_map(|extension| json_in(&extension.path().join("themes")))
                .collect();
            paths.sort();
            files.append(&mut paths);
        }
    }
    files
}

/// Candidate Zed extension directories (where Zed itself keeps them on
/// this system). Shared with `highlight.rs`, which looks for
/// `highlights.scm` assets.
pub(crate) fn zed_extension_dirs() -> Vec<PathBuf> {
    crate::platform::zed_data_dirs()
        .into_iter()
        .map(|d| d.join("extensions"))
        .collect()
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

/// A `#rrggbb(aa)` color laid over `background`: what a translucent one
/// looks like there.
fn parse_hex_over(s: &str, background: Rgb) -> Option<Rgb> {
    let (r, g, b) = parse_hex(s)?;
    let alpha = s
        .strip_prefix('#')
        .filter(|h| h.len() == 8)
        .and_then(|h| u8::from_str_radix(&h[6..], 16).ok())
        .map_or(1.0, |a| a as f32 / 255.0);
    let mix = |c: u8, under: u8| (c as f32 * alpha + under as f32 * (1.0 - alpha)).round() as u8;
    Some((
        mix(r, background.0),
        mix(g, background.1),
        mix(b, background.2),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translucent_colors_are_laid_over_the_background() {
        let bg = (0, 0, 0);
        assert_eq!(parse_hex_over("#ffffff", bg), Some((255, 255, 255)));
        assert_eq!(parse_hex_over("#ffffff80", bg), Some((128, 128, 128)));
        assert_eq!(
            parse_hex_over("#20406000", (10, 10, 10)),
            Some((10, 10, 10))
        );
        assert_eq!(parse_hex_over("nope", bg), None);
    }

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
    fn dark_and_light_backgrounds() {
        let mut theme = Theme::default();
        assert!(theme.is_dark());
        theme.background = (0xfa, 0xfa, 0xfa);
        assert!(!theme.is_dark());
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
    fn a_theme_is_found_by_its_variants_name() {
        let family = |names: &[&str]| {
            let variants: Vec<Value> = names
                .iter()
                .map(|name| serde_json::json!({ "name": name, "style": {} }))
                .collect();
            serde_json::json!({ "themes": variants })
        };
        let files = vec![
            (
                "ayu".to_string(),
                family(&["Ayu Dark", "Ayu Light", "Ayu Mirage"]),
            ),
            ("zedokai".to_string(), family(&["Zedokai", "Zedokai Light"])),
        ];
        // A variant's whole name, whatever the case.
        assert_eq!(pick("ayu light", &files), Some((0, 1)));
        assert_eq!(pick("Ayu Mirage", &files), Some((0, 2)));
        // A file's name: its first variant, as Zed shows it.
        assert_eq!(pick("ayu", &files), Some((0, 0)));
        assert_eq!(pick("zedok", &files), Some((1, 0)));
        // Part of a variant's name.
        assert_eq!(pick("mirage", &files), Some((0, 2)));
        assert_eq!(pick("light", &files), Some((0, 1)));
        assert_eq!(pick("solarized", &files), None);
        assert_eq!(pick("", &files), None);

        let theme = Theme::from_zed_variant("ayu", &files[0].1, 1);
        assert_eq!(theme.name, "Ayu Light");
    }

    /// Every color of the built-in palette is easy to read on its
    /// background (WCAG's contrast ratio, 4.5:1 for text), comments a
    /// little less (3:1), as they are meant to be quieter.
    #[test]
    fn the_built_in_colors_are_easy_to_read() {
        fn luminance((r, g, b): Rgb) -> f64 {
            let linear = |c: u8| {
                let c = f64::from(c) / 255.0;
                if c <= 0.039_28 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        let contrast = |a: Rgb, b: Rgb| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let theme = Theme::default();
        let bg = theme.background;
        let mut colors: Vec<(&str, Rgb)> = theme
            .syntax
            .iter()
            .map(|(scope, color)| (scope.as_str(), *color))
            .collect();
        colors.extend([
            ("foreground", theme.foreground),
            ("error", theme.error),
            ("warning", theme.warning),
            ("info", theme.info),
        ]);
        for (name, color) in colors {
            let least = if name == "comment" { 3.0 } else { 4.5 };
            let ratio = contrast(color, bg);
            assert!(ratio >= least, "{name}: {ratio:.2}");
        }
    }

    #[test]
    fn malformed_json_falls_back_to_defaults() {
        let json = serde_json::json!({ "not": "a zed theme" });
        let theme = Theme::from_zed_json("weird", &json);
        assert_eq!(theme.name, "weird");
        // Defaults survive: the foreground is still the built-in one.
        assert_eq!(theme.foreground, Theme::default().foreground);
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
