//! Small conversions between theme colors, wgpu colors and cosmic-text
//! attributes, shared by everything that draws.

use glyphon::cosmic_text::{AttrsList, Fallback, PlatformFallback};
use glyphon::{Attrs, Color, Family};
use unicode_script::Script;

use crate::highlight::LineSpan;
use crate::theme::{Rgb, Theme};

/// Underline color per diagnostic severity (1=error .. 4=hint), from the
/// theme's diagnostic colors.
pub(crate) fn severity_color(theme: &Theme, severity: u8) -> [f32; 4] {
    match severity {
        1 => rgba(theme.error),
        2 => rgba(theme.warning),
        3 => rgba(theme.info),
        _ => rgba(theme.hint),
    }
}

/// A theme RGB triple as a linear-ish RGBA float vector for the rect pipeline.
pub(crate) fn rgba(rgb: Rgb) -> [f32; 4] {
    [
        rgb.0 as f32 / 255.0,
        rgb.1 as f32 / 255.0,
        rgb.2 as f32 / 255.0,
        1.0,
    ]
}

/// A theme RGB triple as a glyphon text `Color`.
pub(crate) fn rgb(color: Rgb) -> Color {
    Color::rgb(color.0, color.1, color.2)
}

/// The theme background, brightened by `factor` (1.0 = unchanged, >1 = lighter,
/// <1 = darker). Used to derive the chrome colors (tab bar, separators) from
/// whichever theme is active, so light themes get light chrome.
pub(crate) fn shade(rgb: Rgb, factor: f32) -> [f32; 4] {
    [
        (rgb.0 as f32 / 255.0 * factor).min(1.0),
        (rgb.1 as f32 / 255.0 * factor).min(1.0),
        (rgb.2 as f32 / 255.0 * factor).min(1.0),
        1.0,
    ]
}

/// Convert an LSP character offset (UTF-16 code units from line start)
/// to a byte index into a UTF-8 line. Clamps to the line end.
pub(crate) fn lsp_char_to_byte(line: &str, char_offset: usize) -> usize {
    let mut utf16 = 0usize;
    for (byte_idx, ch) in line.char_indices() {
        if utf16 >= char_offset {
            return byte_idx;
        }
        utf16 += ch.len_utf16();
    }
    line.len()
}

/// The font family of documents and the terminal, when the settings name
/// one. (Text attributes borrow the name for as long as shaped text
/// lives, so a name, once set, is kept for good.)
static DOCUMENT_FONT: std::sync::RwLock<Option<&'static str>> = std::sync::RwLock::new(None);

/// The font that comes with the app (see `assets/fonts`): what text is
/// set in unless the settings name another.
pub(crate) const BUNDLED_FONT: &str = "Fira Code";

/// The icons font that comes with the app (Nerd Fonts' symbols, see
/// `assets/fonts`): what the icons prompts and other terminal programs draw
/// with are taken from when the font in use does not have them.
pub(crate) const ICON_FONT: &str = "Symbols Nerd Font Mono";

/// The fonts text is set in: the system's, and those that come with the
/// app, the bundled font being what "monospace" means, so that the look
/// does not depend on which fonts a system has, or whether it has any.
///
/// The app's fonts are added before the font system is made from them:
/// it notes which fonts are monospaced when it is made, and a monospaced
/// font is where a character missing from a monospaced font is looked
/// for first.
pub(crate) fn font_system() -> glyphon::FontSystem {
    let (locale, db) = glyphon::FontSystem::new().into_locale_and_db();
    with_bundled_fonts(locale, db)
}

/// The font system of `db`'s fonts and the app's.
fn with_bundled_fonts(
    locale: String,
    mut db: glyphon::cosmic_text::fontdb::Database,
) -> glyphon::FontSystem {
    for face in [
        &include_bytes!("../../assets/fonts/FiraCode-Regular.ttf")[..],
        &include_bytes!("../../assets/fonts/FiraCode-Bold.ttf")[..],
        &include_bytes!("../../assets/fonts/SymbolsNerdFontMono-Regular.ttf")[..],
    ] {
        db.load_font_data(face.to_vec());
    }
    db.set_monospace_family(BUNDLED_FONT);
    glyphon::FontSystem::new_with_locale_and_db_and_fallback(locale, db, IconsFirst::new())
}

/// Where a character a font does not have is looked for: as on the
/// platform, with the icons font first among the fonts tried for any
/// script (for a font named in the settings, which need not be
/// monospaced).
struct IconsFirst {
    platform: PlatformFallback,
    common: Vec<&'static str>,
}

impl IconsFirst {
    fn new() -> IconsFirst {
        let platform = PlatformFallback;
        let mut common = vec![ICON_FONT];
        common.extend_from_slice(platform.common_fallback());
        IconsFirst { platform, common }
    }
}

impl Fallback for IconsFirst {
    fn common_fallback(&self) -> &[&'static str] {
        &self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        self.platform.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        self.platform.script_fallback(script, locale)
    }
}

/// Whether text is set with the font's ligatures (`->` as an arrow).
static LIGATURES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn ligatures on or off. True if that is a change.
pub(crate) fn set_ligatures(on: bool) -> bool {
    LIGATURES.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// The attributes of text in the document font: the family, and no
/// ligatures unless they are asked for.
pub(crate) fn document_attrs() -> Attrs<'static> {
    let attrs = Attrs::new().family(document_family());
    if LIGATURES.load(std::sync::atomic::Ordering::Relaxed) {
        return attrs;
    }
    use glyphon::cosmic_text::{FeatureTag, FontFeatures};
    let mut features = FontFeatures::new();
    // (Coding fonts make theirs with contextual alternates.)
    features
        .disable(FeatureTag::CONTEXTUAL_ALTERNATES)
        .disable(FeatureTag::STANDARD_LIGATURES)
        .disable(FeatureTag::CONTEXTUAL_LIGATURES);
    attrs.font_features(features)
}

/// Set that font family; `None` is the font that comes with the app.
pub(crate) fn set_document_font(name: Option<&str>) {
    let Ok(mut font) = DOCUMENT_FONT.write() else {
        return;
    };
    if *font != name {
        *font = name.map(|name| &*Box::leak(name.to_string().into_boxed_str()));
    }
}

/// The font family of documents (and of the terminal, unless it has one
/// of its own).
pub(crate) fn document_family() -> Family<'static> {
    match DOCUMENT_FONT.read().ok().and_then(|font| *font) {
        Some(name) => Family::Name(name),
        None => Family::Monospace,
    }
}

/// The terminal's font family, when the settings name one of its own.
static TERMINAL_FONT: std::sync::RwLock<Option<&'static str>> = std::sync::RwLock::new(None);

/// Set the terminal's font family; `None` is the documents'.
pub(crate) fn set_terminal_font(name: Option<&str>) {
    let Ok(mut font) = TERMINAL_FONT.write() else {
        return;
    };
    if *font != name {
        *font = name.map(|name| &*Box::leak(name.to_string().into_boxed_str()));
    }
}

/// The attributes of text in the terminal: `document_attrs`, in the
/// terminal's font if it has one of its own.
pub(crate) fn terminal_attrs() -> Attrs<'static> {
    match TERMINAL_FONT.read().ok().and_then(|font| *font) {
        Some(name) => document_attrs().family(Family::Name(name)),
        None => document_attrs(),
    }
}

/// Base text attributes: the document font, the theme's foreground color.
pub(crate) fn base_attrs(theme: &Theme) -> Attrs<'static> {
    document_attrs().color(Color::rgb(
        theme.foreground.0,
        theme.foreground.1,
        theme.foreground.2,
    ))
}

/// The attributes of one document line: the base attributes, with the
/// line's highlight spans colored.
pub(crate) fn line_attrs(spans: &[LineSpan], theme: &Theme) -> AttrsList {
    let base = base_attrs(theme);
    let mut attrs = AttrsList::new(&base);
    for span in spans {
        let color = Color::rgb(span.color.0, span.color.1, span.color.2);
        attrs.add_span(span.range.clone(), &base.clone().color(color));
    }
    attrs
}

#[cfg(test)]
mod font_tests {
    use super::*;
    use glyphon::{Buffer, FontSystem, Metrics, Shaping, Weight};

    /// The glyphs `text` is set with (their ids, and the font's), with
    /// `attrs`.
    fn glyphs(font_system: &mut FontSystem, text: &str, attrs: &Attrs) -> Vec<(u16, String)> {
        let mut buffer = Buffer::new(font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(None, None);
        buffer.set_text(text, attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(font_system, false);
        let run = buffer.layout_runs().next().expect("a row");
        run.glyphs
            .iter()
            .map(|glyph| {
                let face = font_system.db().face(glyph.font_id).expect("the face");
                (glyph.glyph_id, face.families[0].0.clone())
            })
            .collect()
    }

    #[test]
    fn the_bundled_font_is_what_monospace_means() {
        let mut font_system = font_system();
        let monospace = Attrs::new().family(Family::Monospace);
        for attrs in [monospace.clone(), monospace.clone().weight(Weight::BOLD)] {
            let set = glyphs(&mut font_system, "fn main", &attrs);
            assert_eq!(set.len(), 7);
            assert!(
                set.iter().all(|(_, family)| family == BUNDLED_FONT),
                "{set:?}"
            );
        }
        // Regular and bold are faces of their own.
        let ids = |attrs: &Attrs, font_system: &mut FontSystem| {
            let mut buffer = Buffer::new(font_system, Metrics::new(16.0, 20.0));
            buffer.set_text("a", attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            buffer.layout_runs().next().unwrap().glyphs[0].font_id
        };
        assert_ne!(
            ids(&monospace, &mut font_system),
            ids(&monospace.clone().weight(Weight::BOLD), &mut font_system)
        );
    }

    /// The icons terminal programs draw with Nerd Fonts' characters
    /// (a half circle of Powerline Extra, a folder, Rust's logo, one of Material Design's
    /// beyond the first 65 536 characters) are found, whether the font in
    /// use is "monospace" or one named. (On a system with a Nerd Font of
    /// its own that one may be taken; both have the icons.)
    #[test]
    fn icons_are_found_whatever_the_font() {
        let mut font_system = font_system();
        let icons = "\u{e0b4}\u{f07b}\u{e7a8}\u{f0219}";
        for attrs in [
            Attrs::new().family(Family::Monospace),
            Attrs::new().family(Family::Monospace).weight(Weight::BOLD),
            Attrs::new().family(Family::Name(BUNDLED_FONT)),
        ] {
            let set = glyphs(&mut font_system, icons, &attrs);
            assert_eq!(set.len(), 4, "{set:?}");
            assert!(
                set.iter()
                    .all(|(id, family)| *id != 0 && family.contains("Nerd Font")),
                "{set:?}"
            );
        }
        // Without fonts of the system's, the icons are the app's.
        let mut alone = with_bundled_fonts(
            "en-US".to_string(),
            glyphon::cosmic_text::fontdb::Database::new(),
        );
        for attrs in [
            Attrs::new().family(Family::Monospace),
            Attrs::new().family(Family::Name(BUNDLED_FONT)),
        ] {
            let set = glyphs(&mut alone, icons, &attrs);
            assert!(
                set.iter()
                    .all(|(id, family)| *id != 0 && family == ICON_FONT),
                "{set:?}"
            );
        }
        // The app's fonts count as monospaced (they were known when the font
        // system was made).
        for family in [BUNDLED_FONT, ICON_FONT] {
            let face = font_system
                .db()
                .faces()
                .find(|face| face.families.iter().any(|(name, _)| name == family))
                .expect("the font is loaded");
            assert!(font_system.is_monospace(face.id), "{family}");
        }
    }

    #[test]
    fn ligatures_are_off_unless_asked_for() {
        let mut font_system = font_system();
        let with = Attrs::new().family(Family::Monospace);
        let without = document_attrs();
        // `->` is an arrow with ligatures, a hyphen and a greater-than
        // sign without; plain letters are the same either way.
        assert_ne!(
            glyphs(&mut font_system, "->", &with),
            glyphs(&mut font_system, "->", &without)
        );
        let plain = glyphs(&mut font_system, "-", &with)
            .into_iter()
            .chain(glyphs(&mut font_system, ">", &with))
            .collect::<Vec<_>>();
        assert_eq!(glyphs(&mut font_system, "->", &without), plain);
        assert_eq!(
            glyphs(&mut font_system, "abc", &with),
            glyphs(&mut font_system, "abc", &without)
        );
    }
}
