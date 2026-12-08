//! Small conversions between theme colors, wgpu colors and cosmic-text
//! attributes, shared by everything that draws.

use glyphon::cosmic_text::AttrsList;
use glyphon::{Attrs, Color, Family};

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

/// Base text attributes: monospace, the theme's foreground color.
pub(crate) fn base_attrs(theme: &Theme) -> Attrs<'static> {
    Attrs::new().family(Family::Monospace).color(Color::rgb(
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
