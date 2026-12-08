//! Small conversions between theme colors, wgpu colors and cosmic-text
//! attributes, shared by everything that draws.

use glyphon::{Attrs, Color, Family};

use crate::highlight::Span;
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

/// Split `text` at the highlight spans into `(slice, attrs)` pairs for
/// cosmic-text's `set_rich_text`. Spans must be byte-aligned to char
/// boundaries (tree-sitter guarantees this) and are applied in order;
/// overlapping spans are dropped (outermost wins).
pub(crate) fn rich_text<'a>(
    text: &'a str,
    spans: Vec<Span>,
    theme: &Theme,
) -> Vec<(&'a str, Attrs<'a>)> {
    let base = base_attrs(theme);
    let mut out = Vec::new();
    let mut pos = 0;
    for span in spans {
        // Skip spans that overlap what we've already emitted, or fall
        // outside the text (defensive; shouldn't happen with tree-sitter).
        if span.range.start < pos || span.range.end > text.len() {
            continue;
        }
        if span.range.start > pos {
            out.push((&text[pos..span.range.start], base.clone()));
        }
        let attrs = base
            .clone()
            .color(Color::rgb(span.color.0, span.color.1, span.color.2));
        out.push((&text[span.range.clone()], attrs));
        pos = span.range.end;
    }
    if pos < text.len() {
        out.push((&text[pos..], base));
    }
    out
}
